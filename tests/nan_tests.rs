//! One wire encoding for NaN (CORELIB_PLAN §4.6, §6.5), exercised directly.
//!
//! The shared vectors carry no NaN because JSON cannot, so this suite is the
//! only thing that pins the rule:
//!
//! * every NaN — quiet, signalling, negative, with a payload — is written as
//!   `0x7FC00000` / `0x7FF8000000000000`, through every entry point that can
//!   write a float: `write_fp32`, `write_fp64`, `write_array_fp32`,
//!   `write_array_fp64` and the byte-taking `write_fixlen`;
//! * every NaN pattern decodes, and is delivered as a NaN;
//! * every other value keeps its exact bits, also next to a NaN.
//!
//! Like `config_tests`, the file compiles and runs under any feature subset.
//! Wire bytes are written out by hand, so an encoder and a decoder that agreed
//! on something else would still fail.
#![cfg(feature = "fixlen")]

use sofab::{FixlenType, IStream, OStream, Result, Status, Visitor, MIN_OUTPUT_BUFFER};

/// Encode with a buffer that holds everything, and again through the smallest
/// buffer a sink may have, where every byte is a flush of its own.
fn encode(write: impl Fn(&mut dyn Writer)) -> Vec<u8> {
    let mut buf = [0u8; 512];
    let used = {
        let mut os = OStream::new(&mut buf);
        write(&mut os);
        os.bytes_used()
    };
    let mut streamed = Vec::new();
    {
        let mut tiny = [0u8; MIN_OUTPUT_BUFFER];
        let sink = |chunk: &[u8]| streamed.extend_from_slice(chunk);
        let mut os = OStream::with_flush(&mut tiny, 0, sink).unwrap();
        write(&mut os);
        os.flush();
    }
    assert_eq!(streamed, &buf[..used], "streamed and one-shot bytes differ");
    streamed
}

/// The float writers of an [`OStream`], whatever its sink type.
trait Writer {
    fn fp32(&mut self, id: u32, v: f32) -> Result<()>;
    #[cfg(feature = "fp64")]
    fn fp64(&mut self, id: u32, v: f64) -> Result<()>;
    fn fixlen(&mut self, id: u32, data: &[u8], subtype: FixlenType) -> Result<()>;
    #[cfg(feature = "array")]
    fn array_fp32(&mut self, id: u32, v: &[f32]) -> Result<()>;
    #[cfg(all(feature = "array", feature = "fp64"))]
    fn array_fp64(&mut self, id: u32, v: &[f64]) -> Result<()>;
}

impl<F: sofab::Flush> Writer for OStream<'_, F> {
    fn fp32(&mut self, id: u32, v: f32) -> Result<()> {
        self.write_fp32(id, v)
    }
    #[cfg(feature = "fp64")]
    fn fp64(&mut self, id: u32, v: f64) -> Result<()> {
        self.write_fp64(id, v)
    }
    fn fixlen(&mut self, id: u32, data: &[u8], subtype: FixlenType) -> Result<()> {
        self.write_fixlen(id, data, subtype)
    }
    #[cfg(feature = "array")]
    fn array_fp32(&mut self, id: u32, v: &[f32]) -> Result<()> {
        self.write_array_fp32(id, v)
    }
    #[cfg(all(feature = "array", feature = "fp64"))]
    fn array_fp64(&mut self, id: u32, v: &[f64]) -> Result<()> {
        self.write_array_fp64(id, v)
    }
}

/// Every float delivered, in order, scalar or element.
#[derive(Default)]
struct Floats {
    fp32: Vec<f32>,
    #[cfg(feature = "fp64")]
    fp64: Vec<f64>,
}

impl Visitor for Floats {
    fn fp32(&mut self, _id: u32, v: f32) {
        self.fp32.push(v);
    }
    #[cfg(feature = "fp64")]
    fn fp64(&mut self, _id: u32, v: f64) {
        self.fp64.push(v);
    }
}

/// Decode `wire` in chunks of `step` bytes.
fn decode(wire: &[u8], step: usize) -> Floats {
    let mut v = Floats::default();
    let mut is = IStream::new();
    let mut last = Ok(Status::Incomplete);
    for chunk in wire.chunks(step) {
        last = is.feed(chunk, &mut v);
    }
    assert_eq!(last, Ok(Status::Complete), "{wire:02x?}");
    v
}

/// The tests of one float width. `$fixlen_word` is the byte that precedes the
/// payload: `(width << 3) | subtype`.
macro_rules! nan_suite {
    (
        $modname:ident, $f:ident, $bits:ident, $sub:expr, $fixlen_word:expr,
        $write:ident, $write_array:ident, canonical: $canonical:expr,
        canonical_bytes: $canonical_bytes:expr, nans: $nans:expr, exact: $exact:expr
    ) => {
        mod $modname {
            use super::*;

            const NANS: &[$bits] = &$nans;
            const EXACT: &[$bits] = &$exact;

            /// `[ header id 1 ][ fixlen_word ][ payload ]`, by hand.
            fn scalar_wire(bits: $bits) -> Vec<u8> {
                let mut w = vec![0x0A, $fixlen_word];
                w.extend_from_slice(&bits.to_le_bytes());
                w
            }

            /// `[ header id 1 ][ count ][ fixlen_word ][ payload… ]`, by hand.
            #[cfg(feature = "array")]
            fn array_wire(bits: &[$bits]) -> Vec<u8> {
                let mut w = vec![0x0D, u8::try_from(bits.len()).unwrap(), $fixlen_word];
                assert!(bits.len() < 0x80);
                for b in bits {
                    w.extend_from_slice(&b.to_le_bytes());
                }
                w
            }

            /// Every NaN between neighbours that must not change.
            #[cfg(feature = "array")]
            fn mixed() -> (Vec<$bits>, Vec<$bits>) {
                let mut given = Vec::new();
                let mut written = Vec::new();
                for (i, &nan) in NANS.iter().enumerate() {
                    let other = EXACT[i % EXACT.len()];
                    given.extend([nan, other]);
                    written.extend([$canonical, other]);
                }
                // Every exact value once, whatever the two lengths are.
                given.extend_from_slice(EXACT);
                written.extend_from_slice(EXACT);
                (given, written)
            }

            #[test]
            fn the_tables_hold_what_they_claim() {
                assert!(NANS.iter().all(|&b| $f::from_bits(b).is_nan()));
                assert!(EXACT.iter().all(|&b| !$f::from_bits(b).is_nan()));
                let canonical: $bits = $canonical;
                assert_eq!(canonical.to_le_bytes(), $canonical_bytes);
            }

            #[test]
            fn a_scalar_nan_is_written_canonically() {
                for &b in NANS {
                    let wire = encode(|os| os.$write(1, $f::from_bits(b)).unwrap());
                    assert_eq!(wire[..2], [0x0A, $fixlen_word]);
                    assert_eq!(wire[2..], $canonical_bytes, "{b:#x}");
                }
            }

            #[test]
            fn every_other_scalar_keeps_its_bits() {
                for &b in EXACT {
                    let wire = encode(|os| os.$write(1, $f::from_bits(b)).unwrap());
                    assert_eq!(wire, scalar_wire(b), "{b:#x}");
                }
            }

            /// `write_fixlen` takes the payload as bytes, so the pattern gets
            /// there without ever having been a float.
            #[test]
            fn write_fixlen_applies_the_same_rule() {
                for &b in NANS {
                    let wire = encode(|os| os.fixlen(1, &b.to_le_bytes(), $sub).unwrap());
                    assert_eq!(wire, scalar_wire($canonical), "{b:#x}");
                }
                for &b in EXACT {
                    let wire = encode(|os| os.fixlen(1, &b.to_le_bytes(), $sub).unwrap());
                    assert_eq!(wire, scalar_wire(b), "{b:#x}");
                }
            }

            /// The same bytes in a `blob` are not a float.
            #[test]
            fn a_blob_that_looks_like_a_nan_is_untouched() {
                for &b in NANS {
                    let data = b.to_le_bytes();
                    let wire = encode(|os| os.fixlen(1, &data, FixlenType::Blob).unwrap());
                    assert_eq!(wire[2..], data, "{b:#x}");
                }
            }

            #[cfg(feature = "array")]
            #[test]
            fn array_elements_follow_the_same_rule() {
                for &b in NANS {
                    let wire = encode(|os| os.$write_array(1, &[$f::from_bits(b)]).unwrap());
                    assert_eq!(wire, array_wire(&[$canonical]), "{b:#x}");
                }
                let (given, written) = mixed();
                let given: Vec<$f> = given.into_iter().map($f::from_bits).collect();
                let wire = encode(|os| os.$write_array(1, &given).unwrap());
                assert_eq!(wire, array_wire(&written));
            }

            #[test]
            fn every_scalar_nan_decodes_and_re_encodes_canonically() {
                for &b in NANS {
                    let wire = scalar_wire(b);
                    for step in [wire.len(), 1] {
                        let got = decode(&wire, step).$f();
                        assert_eq!(got.len(), 1);
                        assert!(got[0].is_nan(), "{b:#x}");
                        let again = encode(|os| os.$write(1, got[0]).unwrap());
                        assert_eq!(again, scalar_wire($canonical), "{b:#x}");
                    }
                }
            }

            #[cfg(feature = "array")]
            #[test]
            fn every_nan_element_decodes_and_re_encodes_canonically() {
                let (given, written) = mixed();
                let wire = array_wire(&given);
                for step in [wire.len(), 1] {
                    let got = decode(&wire, step).$f();
                    assert_eq!(got.len(), given.len());
                    for (v, &b) in got.iter().zip(&given) {
                        if $f::from_bits(b).is_nan() {
                            assert!(v.is_nan(), "{b:#x}");
                        } else {
                            assert_eq!(v.to_bits(), b);
                        }
                    }
                    let again = encode(|os| os.$write_array(1, &got).unwrap());
                    assert_eq!(again, array_wire(&written));
                }
            }
        }
    };
}

impl Floats {
    fn f32(self) -> Vec<f32> {
        self.fp32
    }
    #[cfg(feature = "fp64")]
    fn f64(self) -> Vec<f64> {
        self.fp64
    }
}

nan_suite!(
    fp32, f32, u32, FixlenType::Fp32, 0x20, fp32, array_fp32,
    canonical: 0x7FC0_0000,
    canonical_bytes: [0x00, 0x00, 0xC0, 0x7F],
    nans: [
        0x7FC0_0000, // canonical
        0xFFC0_0000, // negative quiet
        0x7F80_0001, // signalling, lowest payload bit
        0x7FA0_0000, // signalling, highest payload bit
        0xFF80_0001, // negative signalling
        0x7FC1_2345, // quiet with a payload
        0x7FFF_FFFF, // all payload bits
        0xFFFF_FFFF,
    ],
    exact: [
        0x0000_0000, // +0
        0x8000_0000, // -0
        0x7F80_0000, // +inf, the neighbour of the first NaN
        0xFF80_0000, // -inf
        0x0000_0001, // smallest subnormal
        0x8000_0001,
        0x7F7F_FFFF, // largest finite
        0xFF7F_FFFF,
        0x3FC0_0000, // 1.5
    ]
);

#[cfg(feature = "fp64")]
nan_suite!(
    fp64, f64, u64, FixlenType::Fp64, 0x41, fp64, array_fp64,
    canonical: 0x7FF8_0000_0000_0000,
    canonical_bytes: [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF8, 0x7F],
    nans: [
        0x7FF8_0000_0000_0000, // canonical
        0xFFF8_0000_0000_0000, // negative quiet
        0x7FF0_0000_0000_0001, // signalling, payload in the low word only
        0x7FF0_0000_8000_0000, // the same, top bit of the low word
        0x7FF0_0001_0000_0000, // signalling, payload in the high word only
        0x7FF4_0000_0000_0000, // the same, highest signalling payload bit
        0xFFF0_0000_0000_0001, // negative signalling
        0x7FF8_1234_5678_9ABC, // quiet with a payload
        0x7FFF_FFFF_FFFF_FFFF, // all payload bits
        0xFFFF_FFFF_FFFF_FFFF,
    ],
    exact: [
        0x0000_0000_0000_0000, // +0
        0x8000_0000_0000_0000, // -0
        0x7FF0_0000_0000_0000, // +inf, the neighbour of the first NaN
        0xFFF0_0000_0000_0000, // -inf
        0x0000_0000_0000_0001, // smallest subnormal
        0x8000_0000_0000_0001,
        0x7FEF_FFFF_FFFF_FFFF, // largest finite: all of the low word set
        0xFFEF_FFFF_FFFF_FFFF,
        0x3FF8_0000_0000_0000, // 1.5
    ]
);
