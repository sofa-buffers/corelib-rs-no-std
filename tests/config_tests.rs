//! Per-configuration behavioural smoke tests.
//!
//! The conformance suites (`vectors_tests`, `ostream_tests`, …) exercise every
//! wire type and therefore only build with all features on. *This* file is the
//! opposite: it compiles and runs under **any** feature subset, because each
//! feature-specific test is `#[cfg]`-gated to exactly the API it uses. That lets
//! the whole feature powerset be tested for real (encode → decode), not just
//! compiled. Run the matrix with:
//!
//! ```text
//! cargo hack --feature-powerset test --test config_tests
//! ```
//!
//! (Every [`Visitor`] method has a default no-op impl, so each tiny recorder
//! below overrides only the callbacks for the type it checks.)

use sofab::{IStream, OStream, Signed, Status, Unsigned, Visitor};

// Scalars (unsigned / signed / boolean) are always available — no feature gate.
#[test]
fn scalars_roundtrip() {
    #[derive(Default)]
    struct V {
        u: Vec<(u32, Unsigned)>,
        s: Vec<(u32, Signed)>,
    }
    impl Visitor for V {
        fn unsigned(&mut self, id: u32, v: Unsigned) {
            self.u.push((id, v));
        }
        fn signed(&mut self, id: u32, v: Signed) {
            self.s.push((id, v));
        }
    }

    let mut buf = [0u8; 64];
    let used = {
        let mut os = OStream::new(&mut buf);
        os.write_unsigned(1, 42).unwrap();
        os.write_signed(2, -7).unwrap();
        os.write_boolean(3, true).unwrap();
        os.bytes_used()
    };
    let mut v = V::default();
    assert_eq!(
        IStream::new().feed(&buf[..used], &mut v),
        Ok(Status::Complete)
    );
    assert_eq!(v.u, [(1, 42), (3, 1)]); // boolean decodes as unsigned 1
    assert_eq!(v.s, [(2, -7)]);
}

#[test]
fn value_width_matches_config() {
    #[cfg(feature = "value64")]
    assert_eq!(sofab::config::VALUE_BITS, 64);
    #[cfg(not(feature = "value64"))]
    assert_eq!(sofab::config::VALUE_BITS, 32);
    assert_eq!(sofab::config::VALUE_BITS, Unsigned::BITS);
}

/// With 64-bit values, a value above `u32::MAX` round-trips.
#[cfg(feature = "value64")]
#[test]
fn wide_value_roundtrips() {
    #[derive(Default)]
    struct V {
        u: Vec<Unsigned>,
    }
    impl Visitor for V {
        fn unsigned(&mut self, _id: u32, v: Unsigned) {
            self.u.push(v);
        }
    }
    let big: Unsigned = 5_000_000_000; // > u32::MAX
    let mut buf = [0u8; 16];
    let used = {
        let mut os = OStream::new(&mut buf);
        os.write_unsigned(1, big).unwrap();
        os.bytes_used()
    };
    let mut v = V::default();
    assert_eq!(
        IStream::new().feed(&buf[..used], &mut v),
        Ok(Status::Complete)
    );
    assert_eq!(v.u, [big]);
}

/// With 32-bit values, a varint whose continuation runs past 32 bits is rejected
/// (matching a 32-bit `sofab_value_t` build of the C reference).
#[cfg(not(feature = "value64"))]
#[test]
fn over_wide_varint_is_rejected() {
    struct Ignore;
    impl Visitor for Ignore {}
    // id 0, unsigned wire type, then five 0x.. continuation bytes (35 bits).
    let bytes = [0x00u8, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    let mut is = IStream::new();
    assert!(is.feed(&bytes, &mut Ignore).is_err());
}

/// The field header is `(id << 3) | type`, accumulated in the value type. With
/// `value64` off that type is 32 bits, so any id `>= 2^29` has its top three
/// bits shifted off the value word. The encoder must **reject** such an id
/// (documentation §5.1.2 forbids reporting partial output as complete; §6.3
/// makes an out-of-range id `InvalidArgument`), not truncate it onto the wire
/// and return `Ok`. Boundary: `2^29 − 1` is the largest id that still fits;
/// `2^29` is the first that does not.
#[cfg(not(feature = "value64"))]
#[test]
fn encode_id_above_32bit_ceiling_is_rejected() {
    use sofab::Error;
    const CEILING: u32 = (1 << 29) - 1; // 0x1FFF_FFFF

    // Largest id that fits: accepted, and it decodes back to the *same* id —
    // proof the header reached the wire whole rather than being truncated.
    #[derive(Default)]
    struct V {
        ids: Vec<u32>,
    }
    impl Visitor for V {
        fn unsigned(&mut self, id: u32, _v: Unsigned) {
            self.ids.push(id);
        }
    }
    let mut buf = [0u8; 16];
    let used = {
        let mut os = OStream::new(&mut buf);
        os.write_unsigned(CEILING, 1).unwrap();
        os.bytes_used()
    };
    let mut v = V::default();
    assert_eq!(
        IStream::new().feed(&buf[..used], &mut v),
        Ok(Status::Complete)
    );
    assert_eq!(v.ids, [CEILING]);

    // One past the ceiling: rejected, and nothing is emitted — not a truncated
    // success that collapses two schema ids onto one on the wire.
    let mut buf = [0u8; 16];
    let mut os = OStream::new(&mut buf);
    assert_eq!(os.write_unsigned(CEILING + 1, 1), Err(Error::Argument));
    assert_eq!(os.bytes_used(), 0);

    // The lazy sequence opener applies the same width-aware ceiling.
    #[cfg(feature = "sequence")]
    {
        let mut buf = [0u8; 16];
        let mut os = OStream::new(&mut buf);
        assert_eq!(
            os.write_sequence_begin_lazy(CEILING + 1),
            Err(Error::Argument)
        );
    }
}

#[cfg(feature = "fixlen")]
#[test]
fn fixlen_roundtrip() {
    #[derive(Default)]
    struct V {
        fp32: Vec<(u32, u32)>,
        strs: Vec<(u32, Vec<u8>)>,
        blobs: Vec<(u32, Vec<u8>)>,
        pending: Option<(u32, bool, Vec<u8>)>,
    }
    impl V {
        fn acc(&mut self, id: u32, blob: bool, total: usize, off: usize, chunk: &[u8]) {
            if off == 0 {
                self.pending = Some((id, blob, Vec::with_capacity(total)));
            }
            let done = {
                let p = self.pending.as_mut().unwrap();
                p.2.extend_from_slice(chunk);
                p.2.len() == total
            };
            if done {
                let (i, b, buf) = self.pending.take().unwrap();
                if b {
                    self.blobs.push((i, buf));
                } else {
                    self.strs.push((i, buf));
                }
            }
        }
    }
    impl Visitor for V {
        fn fp32(&mut self, id: u32, v: f32) {
            self.fp32.push((id, v.to_bits()));
        }
        fn string(&mut self, id: u32, total: usize, off: usize, c: &[u8]) {
            self.acc(id, false, total, off, c);
        }
        fn blob(&mut self, id: u32, total: usize, off: usize, c: &[u8]) {
            self.acc(id, true, total, off, c);
        }
    }

    let mut buf = [0u8; 64];
    let used = {
        let mut os = OStream::new(&mut buf);
        os.write_fp32(1, 1.5).unwrap();
        os.write_str(2, "hi").unwrap();
        os.write_blob(3, &[9, 8, 7]).unwrap();
        os.bytes_used()
    };
    let mut v = V::default();
    assert_eq!(
        IStream::new().feed(&buf[..used], &mut v),
        Ok(Status::Complete)
    );
    assert_eq!(v.fp32, [(1, 1.5f32.to_bits())]);
    assert_eq!(v.strs, [(2, b"hi".to_vec())]);
    assert_eq!(v.blobs, [(3, vec![9, 8, 7])]);
}

#[cfg(feature = "fp64")]
#[test]
fn fp64_roundtrip() {
    #[derive(Default)]
    struct V {
        fp64: Vec<(u32, u64)>,
    }
    impl Visitor for V {
        fn fp64(&mut self, id: u32, v: f64) {
            self.fp64.push((id, v.to_bits()));
        }
    }
    let mut buf = [0u8; 32];
    let used = {
        let mut os = OStream::new(&mut buf);
        os.write_fp64(1, 2.5).unwrap();
        os.bytes_used()
    };
    let mut v = V::default();
    assert_eq!(
        IStream::new().feed(&buf[..used], &mut v),
        Ok(Status::Complete)
    );
    assert_eq!(v.fp64, [(1, 2.5f64.to_bits())]);
}

/// Float payloads are assembled byte by byte in an accumulator that is shared
/// with (or split across) the decoder's value word, and the split differs per
/// value width — so decode every float one byte per `feed` and check the bits
/// survive the chunk boundaries, in whichever configuration is being built.
/// Negative zero and the smallest subnormal are included because they are
/// exactly the ones a shift/mask slip would quietly normalize. The signalling
/// NaN goes in to come out as the canonical one the encoder writes
/// (CORELIB_PLAN §4.6); decoding every other NaN pattern is in `nan_tests`.
#[cfg(feature = "fixlen")]
#[test]
fn float_payload_survives_byte_at_a_time_feed() {
    #[derive(Default)]
    struct V {
        fp32: Vec<u32>,
        #[cfg(feature = "fp64")]
        fp64: Vec<u64>,
    }
    impl Visitor for V {
        fn fp32(&mut self, _id: u32, v: f32) {
            self.fp32.push(v.to_bits());
        }
        #[cfg(feature = "fp64")]
        fn fp64(&mut self, _id: u32, v: f64) {
            self.fp64.push(v.to_bits());
        }
    }

    let f32s = [
        1.5f32,
        -0.0f32,
        f32::from_bits(0x7F80_0001), // signalling NaN
        f32::from_bits(0x0000_0001), // smallest subnormal
    ];
    #[cfg(feature = "fp64")]
    let f64s = [
        2.5f64,
        -0.0f64,
        f64::from_bits(0x7FF0_0000_0000_0001),
        f64::from_bits(0x0000_0000_0000_0001),
    ];

    let mut buf = [0u8; 128];
    let used = {
        let mut os = OStream::new(&mut buf);
        for (i, v) in f32s.iter().enumerate() {
            os.write_fp32(i as u32, *v).unwrap();
        }
        #[cfg(feature = "fp64")]
        for (i, v) in f64s.iter().enumerate() {
            os.write_fp64(10 + i as u32, *v).unwrap();
        }
        // A trailing integer proves the accumulator was left clean for the
        // varint that follows the last float.
        os.write_unsigned(20, 300).unwrap();
        os.bytes_used()
    };

    let mut v = V::default();
    let mut is = IStream::new();
    let mut last = Ok(Status::Complete);
    for &b in &buf[..used] {
        last = is.feed(&[b], &mut v);
    }
    assert_eq!(last, Ok(Status::Complete));
    let mut want32 = f32s.map(f32::to_bits);
    want32[2] = 0x7FC0_0000;
    assert_eq!(v.fp32, want32);
    #[cfg(feature = "fp64")]
    {
        let mut want64 = f64s.map(f64::to_bits);
        want64[2] = 0x7FF8_0000_0000_0000;
        assert_eq!(v.fp64, want64);
    }
}

#[cfg(feature = "array")]
#[test]
fn integer_array_roundtrip() {
    use sofab::ArrayKind;
    #[derive(Default)]
    struct V {
        begins: Vec<(u32, usize)>,
        u: Vec<Unsigned>,
        s: Vec<Signed>,
    }
    impl Visitor for V {
        fn array_begin(&mut self, id: u32, _kind: ArrayKind, n: usize) {
            self.begins.push((id, n));
        }
        fn unsigned(&mut self, _id: u32, v: Unsigned) {
            self.u.push(v);
        }
        fn signed(&mut self, _id: u32, v: Signed) {
            self.s.push(v);
        }
    }
    let mut buf = [0u8; 64];
    let used = {
        let mut os = OStream::new(&mut buf);
        os.write_array_unsigned(1, &[10u32, 20, 30]).unwrap();
        os.write_array_signed(2, &[-1i32, -2]).unwrap();
        os.bytes_used()
    };
    let mut v = V::default();
    assert_eq!(
        IStream::new().feed(&buf[..used], &mut v),
        Ok(Status::Complete)
    );
    assert_eq!(v.begins, [(1, 3), (2, 2)]);
    assert_eq!(v.u, [10, 20, 30]);
    assert_eq!(v.s, [-1, -2]);
}

#[cfg(all(feature = "array", feature = "fixlen"))]
#[test]
fn float_array_roundtrip() {
    #[derive(Default)]
    struct V {
        fp32: Vec<u32>,
    }
    impl Visitor for V {
        fn fp32(&mut self, _id: u32, v: f32) {
            self.fp32.push(v.to_bits());
        }
    }
    let mut buf = [0u8; 64];
    let used = {
        let mut os = OStream::new(&mut buf);
        os.write_array_fp32(1, &[1.0, 2.0]).unwrap();
        os.bytes_used()
    };
    let mut v = V::default();
    assert_eq!(
        IStream::new().feed(&buf[..used], &mut v),
        Ok(Status::Complete)
    );
    assert_eq!(v.fp32, [1.0f32.to_bits(), 2.0f32.to_bits()]);
}

#[cfg(feature = "sequence")]
#[test]
fn sequence_roundtrip() {
    #[derive(Default)]
    struct V {
        // Some(id) = begin, None = end
        frames: Vec<Option<u32>>,
        u: Vec<(u32, Unsigned)>,
    }
    impl Visitor for V {
        fn sequence_begin(&mut self, id: u32) {
            self.frames.push(Some(id));
        }
        fn sequence_end(&mut self) {
            self.frames.push(None);
        }
        fn unsigned(&mut self, id: u32, v: Unsigned) {
            self.u.push((id, v));
        }
    }
    let mut buf = [0u8; 64];
    let used = {
        let mut os = OStream::new(&mut buf);
        os.write_sequence_begin_lazy(1).unwrap();
        os.write_unsigned(2, 99).unwrap();
        os.write_sequence_end().unwrap();
        os.bytes_used()
    };
    let mut v = V::default();
    assert_eq!(
        IStream::new().feed(&buf[..used], &mut v),
        Ok(Status::Complete)
    );
    assert_eq!(v.frames, [Some(1), None]);
    assert_eq!(v.u, [(2, 99)]);
}
