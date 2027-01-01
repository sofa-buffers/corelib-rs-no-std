//! Streaming input stream decoder (port of `istream.c`).
//!
//! [`IStream`] is a byte-at-a-time state machine. Feed it arbitrary chunks with
//! [`IStream::feed`]; it parses field headers and pushes decoded fields to your
//! [`Visitor`]. Scalars and floats are delivered whole; a scalar fixlen field is
//! announced at its length word with [`Visitor::fixlen_begin`] and its
//! string/blob payload then delivered in chunks (so it may exceed RAM); array
//! elements are announced with [`Visitor::array_begin`] and then delivered
//! through the scalar/float callbacks.
//!
//! Unlike the C decoder there is no per-field "bind a destination" step and no
//! explicit skip bookkeeping: a [`Visitor`] simply ignores fields it does not
//! care about. This keeps the port `unsafe`-free while preserving streaming.

use crate::error::{Error, Result};
use crate::types::*;
use crate::varint::{zigzag_decode, VALUE_BITS};
use crate::{Id, Signed, Unsigned};

#[cfg(feature = "array")]
use crate::ArrayKind;
#[cfg(feature = "fixlen")]
use crate::FixlenType;

/// The decode outcome of one [`IStream::feed`] call: where the decoder stands
/// after the bytes it has consumed so far.
///
/// CORELIB_PLAN §5.2.1 names three outcomes — `COMPLETE`, `INCOMPLETE`,
/// `INVALID` — and §5.2.4 makes the returned status *the* answer: there is no
/// `finish`/`finalize` step and no second accessor to ask again, so the two
/// cannot drift apart. This port splits the three across `Result`'s two arms:
///
/// | outcome | how it arrives |
/// |---|---|
/// | `COMPLETE` | `Ok(Status::Complete)` |
/// | `INCOMPLETE` | `Ok(Status::Incomplete)` |
/// | `INVALID` | `Err(`[`Error::InvalidMsg`]`)` |
///
/// `INCOMPLETE` is **not** an error (§5.2.1) and so lives in the success arm
/// with `COMPLETE`; `INVALID` is malformed input and rides the error channel
/// with the `InvalidMessage` code §6.3 pairs it with — as does the terminal
/// [`Error::LimitExceeded`] a generated visitor reports, for which §6.3
/// explicitly admits the error channel as an alternative to a fourth outcome.
/// `?` therefore propagates exactly the terminal verdicts and leaves the
/// ordinary streaming case — every chunk but the last — to be matched:
///
/// ```
/// use sofab::{IStream, Status, Visitor};
/// struct Sink;
/// impl Visitor for Sink {}
///
/// # fn run() -> sofab::Result<()> {
/// let mut is = IStream::new();
/// for chunk in [&[0x08u8][..], &[42u8][..]] {
///     match is.feed(chunk, &mut Sink)? {
///         Status::Complete => {}   // a valid message may end here
///         Status::Incomplete => {} // mid-field: feed the next chunk
///     }
/// }
/// # Ok(())
/// # }
/// # run().unwrap();
/// ```
///
/// It is `#[must_use]` on purpose: a caller that drops the value has thrown the
/// verdict away, and there is no second place to get it back from.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// The consumed bytes end **exactly** at a field boundary with no sequence
    /// left open: a valid message *may* end here (more valid fields could still
    /// extend it).
    Complete,

    /// The consumed bytes end **inside** a field — an unterminated varint, a
    /// fixlen / string / blob payload shorter than its declared length, or an
    /// open sequence. Not a rejection: the decoder keeps its partial state, and
    /// the caller feeds the next chunk to continue. Whether that is acceptable
    /// is the caller's call, because only the caller knows its framing (§5.2.4).
    Incomplete,
}

/// Receives decoded fields from an [`IStream`].
///
/// Every method has a default empty implementation, so an implementor overrides
/// only the field kinds it cares about. Fields that are not handled are simply
/// dropped (the equivalent of "not interested" / skip in the C API).
#[allow(unused_variables)]
pub trait Visitor {
    /// An unsigned integer field, or an unsigned array element.
    fn unsigned(&mut self, id: Id, value: Unsigned) {}

    /// A signed integer field, or a signed array element.
    fn signed(&mut self, id: Id, value: Signed) {}

    /// A 32-bit float field, or an `fp32` array element.
    #[cfg(feature = "fixlen")]
    fn fp32(&mut self, id: Id, value: f32) {}

    /// A 64-bit float field, or an `fp64` array element.
    #[cfg(feature = "fp64")]
    fn fp64(&mut self, id: Id, value: f64) {}

    /// A chunk of a string field. `total` is the full field length; `offset` is
    /// the byte position of this `chunk` within the field. For an empty string
    /// this is called once with `total == 0` and an empty `chunk`.
    ///
    /// The bytes are delivered **raw**: the corelib does not validate UTF-8 or
    /// build a `str`/`String`. A strict consumer (generated code) materializes
    /// the field with `core::str::from_utf8` and reports invalid bytes as
    /// [`Error::InvalidMsg`] — never replacing them with `U+FFFD` or truncating
    /// (MESSAGE_SPEC §8, CORELIB_PLAN §6.4). `blob` payloads are opaque and never
    /// UTF-8-checked.
    #[cfg(feature = "fixlen")]
    fn string(&mut self, id: Id, total: usize, offset: usize, chunk: &[u8]) {}

    /// A chunk of a blob field. See [`Visitor::string`] for the chunking model.
    #[cfg(feature = "fixlen")]
    fn blob(&mut self, id: Id, total: usize, offset: usize, chunk: &[u8]) {}

    /// Start of a scalar fixlen field, announced after its length word is read
    /// and validated and **before** any payload byte. Fired exactly **once** per
    /// field, `total == 0` included, and never for an array element (an array is
    /// announced through [`Visitor::array_begin`] instead).
    ///
    /// This is the scalar twin of `array_begin`, and exists for the same reason:
    /// a schema bound established by the length word alone — a string/blob whose
    /// `total` exceeds a `maxlen` — must be latchable *at the word*. CORELIB_PLAN
    /// §5.2 makes INVALID dominate INCOMPLETE, so a message truncated exactly at
    /// the length word cannot be allowed to degrade to INCOMPLETE while the same
    /// bytes read whole are INVALID; without this callback the only event
    /// carrying `total` is [`Visitor::string`] / [`Visitor::blob`], which cannot
    /// fire for a message that ends there. Raising from this callback is what a
    /// consumer uses to turn the field INVALID at the word.
    ///
    /// `subtype` is the subtype actually on the wire (string / blob / fp32 /
    /// fp64): the corelib knows what *arrived*, not what was *declared*, so a
    /// consumer whose field expects a different subtype treats this as a §7.3
    /// skip rather than measuring `total` against that field's bound.
    #[cfg(feature = "fixlen")]
    fn fixlen_begin(&mut self, id: Id, subtype: FixlenType, total: usize) {}

    /// Start of an array field with `count` elements of the given `kind`. The
    /// elements follow via the scalar / float callbacks with the same `id`.
    ///
    /// Fired exactly **once** per array field, never per element, and always
    /// before the first element and before the array's last element completes.
    /// For an integer array (`VARINTARRAY_UNSIGNED` / `VARINTARRAY_SIGNED`) it
    /// fires as soon as the count varint is read — that is the whole header. For
    /// a fixlen array it fires only after the `fixlen_word` has been read *and*
    /// validated, so `kind` names the element subtype ([`ArrayKind::Fp32`] /
    /// [`ArrayKind::Fp64`]) actually on the wire (CORELIB_PLAN §4.8 step 2). A
    /// consumer that compares `kind` against a declared element type therefore
    /// learns the subtype before it decides anything about the field: a
    /// contradicting subtype means the field is skipped whole (§4.8 step 3,
    /// MESSAGE_SPEC §7.3) and any schema bound on `count` must *not* be applied
    /// to it, because the field was never this array's value.
    ///
    /// The format ceiling on `count` (`ARRAY_MAX`) and the receiver's own array
    /// limits are unaffected by that ordering: they are checked on the count
    /// varint, before this call, and nothing is allocated on the strength of a
    /// count that has not passed them.
    ///
    /// A zero-count array is announced too (with `count == 0` and, for a fixlen
    /// array, the subtype from its `fixlen_word`); no element callback follows.
    #[cfg(feature = "array")]
    fn array_begin(&mut self, id: Id, kind: ArrayKind, count: usize) {}

    /// Start of a nested sequence with the given field `id`.
    #[cfg(feature = "sequence")]
    fn sequence_begin(&mut self, id: Id) {}

    /// End of the current nested sequence.
    #[cfg(feature = "sequence")]
    fn sequence_end(&mut self) {}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Between fields. The start state, and for that reason not `0` in a 64-bit
    /// build without `fixlen`: there every other field of a fresh [`IStream`]
    /// is zero, and an all-zero image makes the compiler call
    /// `__aeabi_memclr8` (154 B on Cortex-M0) instead of storing a few words.
    /// With `fixlen` the initial `fixlen_type` already breaks the zero image,
    /// and the 32-bit state is small enough to be stored inline; both are
    /// smaller with `Idle == 0`.
    Idle = cfg!(all(feature = "value64", not(feature = "fixlen"))) as isize,
    /// Terminal: the bytes consumed so far are malformed. `INVALID` is terminal
    /// (§5.2) — no continuation can make them valid — and most of the conditions
    /// that produce it (a dangling sequence end, an overlong varint, an
    /// over-maximum id) leave the machine at an otherwise clean field boundary,
    /// so the verdict has to be *remembered* rather than recomputed: without
    /// this state the next `feed` would parse on and report `COMPLETE` for a
    /// message the decoder itself has already rejected.
    ///
    /// It lives in `state` rather than in a flag of its own precisely because
    /// this is a state the machine never leaves: an extra byte in `Core` would
    /// be free in the struct's padding but not in flash — it perturbs the
    /// initializer image `IStream::new` stores, which on a 64-bit-value build
    /// costs ~180 B of `.text`, an order of magnitude more than reusing the
    /// state byte.
    Invalid,
    VarintUnsigned,
    VarintSigned,
    #[cfg(feature = "fixlen")]
    FixlenLen,
    #[cfg(feature = "fixlen")]
    FixlenVal,
    #[cfg(feature = "fixlen")]
    FixlenRaw,
    #[cfg(feature = "array")]
    ArrayCount,
    /// The `fixlen_word` of a fixlen array (§4.8), read after its count word.
    /// A state of its own — rather than [`State::FixlenLen`] plus an
    /// "in an array" flag — because the count cannot tell the two words apart:
    /// an empty array leaves `array_remaining` at zero, just as a scalar does.
    #[cfg(all(feature = "array", feature = "fixlen"))]
    FixlenArrayLen,
}

/// The decoder's per-byte state, grouped into one struct.
///
/// `acc` is 64 bits on a `value64` build, so this struct is 8-byte aligned and
/// would carry 7 bytes of tail padding; the mode flags live there **for free**.
/// That packing is what keeps [`IStream`] at 32 bytes with every feature on —
/// the size at (and below) which the compiler zero-initializes it with inline
/// stores instead of linking a ~158-byte `__aeabi_memclr8` helper, which is a
/// bigger flash item than the state machine's own bookkeeping.
struct Core {
    /// Accumulator of the varint being decoded — and, on builds whose value
    /// type is wide enough, of the `fixlen` float payload being assembled
    /// (`float_push`): the two are never in flight at the same time, so they
    /// share one word instead of costing a second one.
    acc: Unsigned,
    /// Payload bits already in `acc`. Non-zero exactly while a varint is
    /// mid-decode, which is how an unterminated tail is told from a clean field
    /// boundary.
    shift: u8,
    state: State,

    /// Element kind of the array whose count word is being read. A fixlen
    /// array's kind is not known yet at that point — it arrives with the
    /// `fixlen_word` — so [`ArrayKind::Fp32`] stands in for "a fixlen array"
    /// until [`IStream::on_fixlen_len`] reads the real one.
    #[cfg(feature = "array")]
    array_kind: ArrayKind,

    #[cfg(feature = "fixlen")]
    fixlen_type: FixlenType,

    /// Sequence nesting depth (for balanced start/end validation). `MAX_DEPTH`
    /// is 255, so a byte holds every legal depth.
    #[cfg(feature = "sequence")]
    depth: u8,
}

/// Streaming Sofab decoder.
pub struct IStream {
    core: Core,
    id: Id,

    /// Elements still to come in the array being decoded. Zero for every
    /// scalar field and at every field boundary, so a non-zero value *is* the
    /// "inside an array" flag.
    #[cfg(feature = "array")]
    array_remaining: usize,

    // fixlen context
    #[cfg(feature = "fixlen")]
    fixlen_total: usize,
    #[cfg(feature = "fixlen")]
    fixlen_remaining: usize,

    /// Low half of the float accumulator, for the one build shape whose value
    /// word cannot hold a whole `fp64` payload: 8 payload bytes against a
    /// 4-byte `Core::acc` when `value64` is off. The payload is then assembled
    /// in the two-word window `(acc_lo, Core::acc)` — one extra word, not a
    /// separate 8-byte buffer.
    #[cfg(all(feature = "fp64", not(feature = "value64")))]
    acc_lo: u32,
}

/// `payload << shift` in the value type, for the 7 payload bits of a varint byte.
#[cfg(not(all(feature = "value64", target_pointer_width = "32")))]
#[inline(always)]
fn payload_at(payload: u8, shift: u32) -> Unsigned {
    (payload as Unsigned) << shift
}

/// `payload << shift` for a 64-bit value on a 32-bit target, composed from the
/// two 32-bit halves. A plain `u64 << shift` with a variable count is lowered to
/// a call into the compiler's double-word shift helper (`__aeabi_llsl` on Arm,
/// `__ashldi3` on RISC-V), and this is its only call site in the codec; the
/// halves need only single-word shifts, which every 32-bit core has.
#[cfg(all(feature = "value64", target_pointer_width = "32"))]
#[inline(always)]
fn payload_at(payload: u8, shift: u32) -> Unsigned {
    let p = u32::from(payload);
    if shift < 32 {
        // `(p >> 1) >> (31 - shift)` is `p >> (32 - shift)` without the
        // out-of-range shift by 32 at `shift == 0`.
        (u64::from((p >> 1) >> (31 - shift)) << 32) | u64::from(p << shift)
    } else {
        u64::from(p << (shift - 32)) << 32
    }
}

impl Core {
    /// Feed one byte into the varint currently being decoded.
    ///
    /// Returns the completed value once the terminating byte arrives. Whether
    /// it *has* arrived is read off `shift` rather than returned alongside the
    /// value: `shift != 0` means the varint continues, and an overlong varint
    /// (§4.1) moves the machine to the terminal [`State::Invalid`]. The bare
    /// `Unsigned` comes back in registers; a `(status, value)` enum would be a
    /// 16-byte aggregate on a `value64` build, which no ABI returns in
    /// registers — `push` is `inline(never)` on the path of **every decoded
    /// byte**, and that spelling made it write its answer through a stack slot
    /// (`sret`) the caller then reloaded and re-tagged.
    ///
    /// `inline(never)`: this is the per-byte prologue of every decoder state,
    /// reached from the monomorphized [`IStream::step`]. Left to LTO it gets
    /// inlined into each visitor instantiation's state machine, costing ~1 KB
    /// of flash in a generated-code decoder for a ~50 B saving in the
    /// synthetic probe. Keeping it outlined shares one copy across all states
    /// and visitors, and borrowing only `Core` (not the whole `IStream`) leaves
    /// the surrounding fields promotable to registers.
    #[inline(never)]
    fn push(&mut self, byte: u8) -> Unsigned {
        // Reject an overlong (>value-width) varint before it silently truncates
        // (§4.1/§6.3): a value must not spill past the value width, whether by
        // continuing for another byte or by setting a payload bit above it.
        // This matches corelib-c-cpp (`istream.c`), corelib-rs (`varint.rs`)
        // and corelib-zig.
        //
        // The shift is kept as a byte in `Core` (it has to fit the tail padding
        // there) but computed in the machine's natural width, so the arithmetic
        // costs no repeated byte-truncation.
        let shift = u32::from(self.shift);
        let room = u32::from(VALUE_BITS) - shift; // payload bits below the width

        // `shift` only ever moves in steps of 7 from 0, so `room < 7` picks out
        // exactly one byte position: the last one that can still carry payload
        // (the 10th byte of a 64-bit varint, the 5th of a 32-bit one). *Both*
        // ways a varint can overrun the value width live there — continuing for
        // another byte, or setting a payload bit above the width — so the whole
        // overlong check is this one branch. The separate "continuation bit set
        // but no room left" test the loop used to carry after the terminator
        // check was unreachable for the same reason, and is gone.
        if room < 7 && (byte & 0x80 != 0 || u32::from(byte & 0x7F) >> room != 0) {
            // Terminal, so the accumulator is never read again: only `shift`
            // has to drop to zero, which sends `step` on to the `Invalid` arm.
            self.shift = 0;
            self.state = State::Invalid;
            return 0;
        }

        // OR in the 7 payload bits at the current position.
        self.acc |= payload_at(byte & 0x7F, shift);
        self.shift = (shift + 7) as u8;

        let v = self.acc;
        if byte & 0x80 == 0 {
            self.reset_varint();
        }
        v
    }

    /// Clear the varint accumulator, so the next value starts from zero and
    /// `shift == 0` marks a clean field boundary again.
    #[inline]
    fn reset_varint(&mut self) {
        self.acc = 0;
        self.shift = 0;
    }
}

impl Default for IStream {
    fn default() -> Self {
        Self::new()
    }
}

impl IStream {
    /// Create a fresh decoder ready to accept a new message.
    pub const fn new() -> Self {
        IStream {
            core: Core {
                acc: 0,
                shift: 0,
                state: State::Idle,
                #[cfg(feature = "array")]
                array_kind: ArrayKind::Unsigned,
                // Any subtype will do — `on_fixlen_len` sets it before anything
                // reads it — and a non-zero one keeps the whole struct from
                // being an all-zero image, which the compiler would otherwise
                // materialize by calling a ~158-byte `__aeabi_memclr8` helper
                // instead of storing the few words inline.
                #[cfg(feature = "fixlen")]
                fixlen_type: FixlenType::Blob,
                #[cfg(feature = "sequence")]
                depth: 0,
            },
            id: 0,
            #[cfg(feature = "array")]
            array_remaining: 0,
            #[cfg(feature = "fixlen")]
            fixlen_total: 0,
            #[cfg(feature = "fixlen")]
            fixlen_remaining: 0,
            #[cfg(all(feature = "fp64", not(feature = "value64")))]
            acc_lo: 0,
        }
    }

    /// Feed a chunk of encoded bytes, pushing decoded fields to `visitor`, and
    /// report the three-valued decode outcome of everything consumed *so far*
    /// (`MESSAGE_SPEC.md` §7). The same status holds for a one-shot `feed` of a
    /// whole message and for each `feed` of a streamed chunk sequence — and
    /// **there is no separate finalize step and no second accessor**: this
    /// return value is the whole answer (CORELIB_PLAN §5.2.4).
    ///
    /// * `Ok(`[`Status::Complete`]`)` — **`COMPLETE`**: the consumed bytes end
    ///   **exactly** at a field boundary; a valid message may end here (more
    ///   fields may follow).
    /// * `Ok(`[`Status::Incomplete`]`)` — **`INCOMPLETE`**: the bytes end
    ///   **inside** a field (an unterminated varint, a fixlen / string / blob
    ///   payload short of its declared length) or with a sequence still open.
    ///   Not an error (§5.2.1) — the partial tail is retained and feeding more
    ///   bytes may complete it. End-of-input is the caller's decision, so there
    ///   is no `finish`/`finalize` step.
    /// * [`Err(Error::InvalidMsg)`](Error::InvalidMsg) — **`INVALID`**: the
    ///   bytes are malformed regardless of what follows (varint overflow, bad
    ///   type tag, oversized length/count, nesting past `MAX_DEPTH`, dangling
    ///   sequence end, or a wire type this build does not compile in).
    ///   **Terminal**, and latched: no continuation can make these bytes valid,
    ///   so every later `feed` on this decoder returns `InvalidMsg` again
    ///   without consuming the chunk or delivering a single further field to the
    ///   visitor. Decoding another message means a fresh [`IStream::new`] —
    ///   where to resynchronize the byte stream is the caller's framing
    ///   decision, not the decoder's.
    ///
    ///   **Fields already delivered are not retracted.** Decoding streams, so
    ///   the callbacks for everything ahead of the offending bytes have already
    ///   fired by the time this returns — on this very call, not only on
    ///   earlier ones. The visitor has no "undo" hook and gets no notification;
    ///   the returned outcome is the only truth. A caller must therefore treat
    ///   `Err(Error::InvalidMsg)` as invalidating **everything it collected for
    ///   this message**, not just the part that had not arrived yet. This is
    ///   what a build with a wire-type feature turned off runs into routinely:
    ///   the message is rejected *at* the construct it cannot parse, with every
    ///   preceding field already handed over.
    ///
    /// Decoding can continue across many `feed` calls; the decoder keeps all
    /// state internally. Because the verdict is latched, it does not depend on
    /// where the chunk boundaries fall: feeding a stream one byte at a time
    /// yields the same outcome as feeding it whole.
    pub fn feed<V: Visitor>(&mut self, data: &[u8], visitor: &mut V) -> Result<Status> {
        // §5.2: `INVALID` is terminal. This is what keeps the next chunk from
        // being parsed as if the message were still intact.
        if self.core.state == State::Invalid {
            return Err(Error::InvalidMsg);
        }
        let mut i = 0;
        while i < data.len() {
            // Fast path: stream string/blob payloads in bulk rather than
            // one callback per byte.
            #[cfg(feature = "fixlen")]
            if self.core.state == State::FixlenRaw {
                // Slice the remaining input first, then cap by `fixlen_remaining`;
                // `min` makes `take <= rest.len()`, so the chunk slice carries no
                // panicking bounds check.
                let rest = &data[i..];
                let take = rest.len().min(self.fixlen_remaining);
                let offset = self.fixlen_total - self.fixlen_remaining;
                self.payload_chunk(offset, &rest[..take], visitor);
                self.fixlen_remaining -= take;
                i += take;
                if self.fixlen_remaining == 0 {
                    self.core.state = State::Idle;
                }
                continue;
            }

            if self.step(data[i], visitor).is_err() {
                return Err(self.latch());
            }
            i += 1;
        }

        // §7: the outcome is a property of the bytes consumed so far, read
        // straight off the decoder's own state — no separate finalization gate,
        // and nowhere else to ask. Malformed input already returned
        // `Err(Error::InvalidMsg)` above; reaching here means the bytes are
        // well-formed, so they are either `COMPLETE` (at a field boundary) or
        // `INCOMPLETE` (mid-field / open sequence). We surface `INCOMPLETE`
        // distinctly instead of silently accepting a partial tail as a finished
        // message.
        if self.at_field_boundary() {
            Ok(Status::Complete)
        } else {
            Ok(Status::Incomplete)
        }
    }

    /// Enter the terminal [`State::Invalid`] and hand back the error to return.
    ///
    /// Every error a step can produce is [`Error::InvalidMsg`] — the visitor
    /// callbacks cannot fail, and [`Error::LimitExceeded`] is the generated
    /// visitor's to report, never `feed`'s — so this latches unconditionally
    /// and does not need to look at which error it was. [`Status::Incomplete`]
    /// never reaches here at all: it is not an error, and is computed from the
    /// state after the loop rather than returned by a step.
    ///
    /// `cold` + `inline(never)`: this runs once per broken message, on the way
    /// out, and keeping it out of the per-byte loop's body leaves the loop (and
    /// its register allocation) as it was.
    #[cold]
    #[inline(never)]
    fn latch(&mut self) -> Error {
        self.core.state = State::Invalid;
        Error::InvalidMsg
    }

    /// True when the decoder sits **exactly** at a top-level field boundary: no
    /// half-read header/value varint, no fixlen / string / blob / array payload
    /// in progress, and no sequence left open. This is the only state from which
    /// the consumed bytes form a `COMPLETE` message (§7); any other state means
    /// the bytes end mid-field or with an open sequence and is `INCOMPLETE`.
    ///
    /// It stays **private on purpose**. There is deliberately no
    /// `finish`/`finalize` and no public status accessor: the verdict is
    /// obtained solely from [`feed`](Self::feed)'s return value at every byte
    /// boundary, so there is only one place the answer can come from and nothing
    /// to drift out of step with it (CORELIB_PLAN §5.2.4, §5.3.1). To probe
    /// end-of-input without more bytes, feed an empty chunk — `feed(&[], v)`
    /// returns `Ok(Status::Complete)` iff the stream ended at a clean boundary,
    /// `Ok(Status::Incomplete)` otherwise.
    fn at_field_boundary(&self) -> bool {
        if self.core.state != State::Idle || self.core.shift != 0 {
            // Mid-value, mid-payload, or a partial header varint pending.
            return false;
        }
        #[cfg(feature = "sequence")]
        if self.core.depth != 0 {
            // A sequence-start with no matching sequence-end yet.
            return false;
        }
        true
    }

    fn step<V: Visitor>(&mut self, byte: u8, visitor: &mut V) -> Result<()> {
        // `FixlenVal` is the only byte-oriented state (it copies raw payload
        // bytes); `FixlenRaw` is drained by `feed`'s bulk path and never reaches
        // here. Every remaining state is introduced by a leading varint, so the
        // push-a-byte / "need more" dance is decoded **once** here and the
        // completed value dispatched below — rather than repeated per state.
        #[cfg(feature = "fixlen")]
        if self.core.state == State::FixlenVal {
            return self.step_fixlen_val(byte, visitor);
        }

        let value = self.core.push(byte);
        if self.core.shift != 0 {
            return Ok(()); // the varint continues
        }

        match self.core.state {
            State::Idle => self.on_header(value, visitor),
            // Both integer states end the same way — deliver, then take the
            // next element or leave the field — so they share that tail instead
            // of each carrying a copy of it.
            State::VarintUnsigned | State::VarintSigned => {
                if self.core.state == State::VarintSigned {
                    visitor.signed(self.id, zigzag_decode(value));
                } else {
                    visitor.unsigned(self.id, value);
                }
                self.advance_after_element();
                Ok(())
            }
            #[cfg(feature = "fixlen")]
            State::FixlenLen => self.on_fixlen_len(value, visitor),
            #[cfg(all(feature = "array", feature = "fixlen"))]
            State::FixlenArrayLen => self.on_fixlen_len(value, visitor),
            #[cfg(feature = "array")]
            State::ArrayCount => self.on_array_count(value, visitor),
            // Set by `push` itself for an overlong varint (§4.1).
            State::Invalid => Err(Error::InvalidMsg),
            // Handled before the varint decode (`FixlenVal`) or in `feed`'s
            // bulk path (`FixlenRaw`); this arm just keeps the match exhaustive
            // without a panicking `unreachable!`.
            #[cfg(feature = "fixlen")]
            State::FixlenVal | State::FixlenRaw => Ok(()),
        }
    }

    #[cfg_attr(not(feature = "sequence"), allow(unused_variables))]
    fn on_header<V: Visitor>(&mut self, header: Unsigned, visitor: &mut V) -> Result<()> {
        let wire_type = (header & 0x07) as u8;
        let id = header >> 3;
        if id > ID_MAX as Unsigned {
            return Err(Error::InvalidMsg);
        }
        self.id = id as Id;

        match wire_type {
            T_VARINT_UNSIGNED => self.core.state = State::VarintUnsigned,
            T_VARINT_SIGNED => self.core.state = State::VarintSigned,

            #[cfg(feature = "fixlen")]
            T_FIXLEN => self.core.state = State::FixlenLen,

            #[cfg(feature = "array")]
            T_VARINTARRAY_UNSIGNED => {
                self.core.array_kind = ArrayKind::Unsigned;
                self.core.state = State::ArrayCount;
            }
            #[cfg(feature = "array")]
            T_VARINTARRAY_SIGNED => {
                self.core.array_kind = ArrayKind::Signed;
                self.core.state = State::ArrayCount;
            }
            #[cfg(all(feature = "array", feature = "fixlen"))]
            T_FIXLENARRAY => {
                // The element kind is not known yet — it is carried by the
                // `fixlen_word` that follows the count (§4.8), so `Fp32` only
                // marks a fixlen array here; the real kind is set (and the
                // array announced) in `on_fixlen_len`.
                self.core.array_kind = ArrayKind::Fp32;
                self.core.state = State::ArrayCount;
            }

            #[cfg(feature = "sequence")]
            T_SEQUENCE_START => {
                // Reject nesting beyond the normative MAX_DEPTH (§4.9/§6.2).
                if u32::from(self.core.depth) >= MAX_DEPTH {
                    return Err(Error::InvalidMsg);
                }
                self.core.depth += 1;
                visitor.sequence_begin(self.id);
                // stays in Idle
            }
            #[cfg(feature = "sequence")]
            T_SEQUENCE_END => {
                if self.core.depth == 0 {
                    return Err(Error::InvalidMsg);
                }
                self.core.depth -= 1;
                visitor.sequence_end();
                // stays in Idle
            }

            _ => return Err(Error::InvalidMsg),
        }
        Ok(())
    }

    /// Shared "next element or back to idle" logic, for every element kind.
    ///
    /// Returns `true` when another array element follows — the decoder then
    /// stays in the state that reads one — and otherwise leaves it idle at the
    /// next field boundary.
    #[inline]
    fn advance_after_element(&mut self) -> bool {
        #[cfg(feature = "array")]
        if self.array_remaining != 0 {
            self.array_remaining -= 1;
            if self.array_remaining != 0 {
                return true;
            }
        }
        self.core.state = State::Idle;
        false
    }

    #[cfg(feature = "fixlen")]
    fn on_fixlen_len<V: Visitor>(&mut self, header: Unsigned, visitor: &mut V) -> Result<()> {
        let subtype = FixlenType::from_raw((header & 0x07) as u8)?;
        let length = (header >> 3) as usize;
        // Reject implausibly large fixlen lengths (matches SOFAB_FIXLEN_MAX).
        if header >> 3 > ARRAY_MAX {
            return Err(Error::InvalidMsg);
        }

        self.core.fixlen_type = subtype;
        self.fixlen_total = length;
        self.fixlen_remaining = length;

        // The float subtypes have exactly one legal payload width each; the
        // dynamic ones (string / blob) take whatever length the word declares.
        // Deciding that once here — rather than per subtype in both branches
        // below — turns the wrong-width rejection (§4.6) and the fixed-width
        // rule for array elements (§4.8) into plain comparisons.
        let width = match subtype {
            FixlenType::Fp32 => 4,
            #[cfg(feature = "fp64")]
            FixlenType::Fp64 => 8,
            FixlenType::Str | FixlenType::Blob => 0,
        };
        let legal_float = width != 0 && length == width;

        #[cfg(feature = "array")]
        let in_array = self.core.state == State::FixlenArrayLen;
        #[cfg(not(feature = "array"))]
        let in_array = false;
        // A float of any other width is malformed (§4.6), and so is an array
        // element that is not a fixed-width float at all: §4.8 allows only
        // those. Both are format violations, never a §7.3 schema-mismatch skip,
        // so they are rejected here, before the visitor hears about the field
        // and before any payload byte is consumed or waited for (§5.2).
        if !legal_float && (in_array || width != 0) {
            return Err(Error::InvalidMsg);
        }

        // The second header word of a fixlen array (§4.8). It carries the
        // element subtype, so this — not the count word — is where the array is
        // announced to the visitor.
        #[cfg(feature = "array")]
        if in_array {
            // The two legal widths are the two float kinds, one to one.
            #[cfg(feature = "fp64")]
            let kind = if width == 4 {
                ArrayKind::Fp32
            } else {
                ArrayKind::Fp64
            };
            #[cfg(not(feature = "fp64"))]
            let kind = ArrayKind::Fp32;
            // §4.8 step 2/3: the subtype is known, so the consumer can compare
            // it against a declared element type and skip the whole field
            // before any schema bound on `count` comes into play.
            visitor.array_begin(self.id, kind, self.array_remaining);

            if self.array_remaining == 0 {
                // An empty fixlen array still carries its `fixlen_word` (so an
                // empty fp32 stays distinct from an empty fp64), but no payload
                // follows: resume at the next field without entering `FixlenVal`.
                self.core.state = State::Idle;
            } else {
                self.core.state = State::FixlenVal;
            }
            return Ok(());
        }

        // Announce the scalar field at its length word — after the word is read
        // and validated, before any payload byte — so a schema `maxlen`
        // violation is latchable *here* (CORELIB_PLAN §5.2, and see
        // [`Visitor::fixlen_begin`]): a message that ends exactly at this word
        // must stay INVALID rather than degrade to INCOMPLETE. This is the
        // scalar twin of the `array_begin` above; the array case has already
        // returned, so this fires once per scalar fixlen field, `total == 0`
        // included.
        visitor.fixlen_begin(self.id, subtype, length);

        if width != 0 {
            self.core.state = State::FixlenVal;
            return Ok(());
        }

        // A scalar string/blob field: the array case (where these subtypes are
        // illegal) already returned above.
        if length == 0 {
            // An empty string/blob has no payload to stream, so it is delivered
            // as the single zero-length chunk the callback contract promises.
            self.payload_chunk(0, &[], visitor);
            self.core.state = State::Idle;
        } else {
            self.core.state = State::FixlenRaw;
        }
        Ok(())
    }

    /// Hand one chunk of a string/blob payload to the visitor. Only those two
    /// subtypes ever carry a streamed payload (`on_fixlen_len` sends the float
    /// ones to `FixlenVal`), so anything that is not a blob is the string.
    #[cfg(feature = "fixlen")]
    fn payload_chunk<V: Visitor>(&self, offset: usize, chunk: &[u8], visitor: &mut V) {
        if self.core.fixlen_type == FixlenType::Blob {
            visitor.blob(self.id, self.fixlen_total, offset, chunk);
        } else {
            visitor.string(self.id, self.fixlen_total, offset, chunk);
        }
    }

    /// Absorb one byte of an `fp32` / `fp64` payload.
    ///
    /// Bytes arrive least-significant first and are shifted in from the top, so
    /// after `n` bytes the payload occupies the accumulator's top `8 * n` bits
    /// in wire order. Both shifts are by a constant, so this needs no
    /// variable-shift helper and no index that has to be proven in bounds.
    #[cfg(feature = "fixlen")]
    #[inline]
    fn float_push(&mut self, byte: u8) {
        #[cfg(any(feature = "value64", not(feature = "fp64")))]
        {
            self.core.acc = (self.core.acc >> 8) | ((byte as Unsigned) << (Unsigned::BITS - 8));
        }
        // Same shift, carried across the two-word window (see `acc_lo`): the
        // byte enters at the top of the high word and each word hands its
        // lowest byte down to the next.
        #[cfg(all(feature = "fp64", not(feature = "value64")))]
        {
            self.acc_lo = (self.acc_lo >> 8) | (self.core.acc << 24);
            self.core.acc = (self.core.acc >> 8) | ((byte as Unsigned) << 24);
        }
    }

    /// Take the assembled 4-byte payload as an `f32`, clearing the accumulator
    /// so the next varint starts from zero.
    #[cfg(feature = "fixlen")]
    #[inline]
    fn float_take_f32(&mut self) -> f32 {
        #[cfg(any(feature = "value64", not(feature = "fp64")))]
        {
            // The shift and the cast are both no-ops when the value type is
            // already 32-bit, which is exactly what makes one expression serve
            // both widths.
            #[allow(clippy::unnecessary_cast)]
            let bits = (self.core.acc >> (Unsigned::BITS - 32)) as u32;
            self.core.acc = 0;
            f32::from_bits(bits)
        }
        // Four bytes fill exactly the window's high word.
        #[cfg(all(feature = "fp64", not(feature = "value64")))]
        {
            let bits = self.core.acc;
            self.core.acc = 0;
            f32::from_bits(bits)
        }
    }

    /// Take the assembled 8-byte payload as an `f64`. See [`float_take_f32`].
    #[cfg(feature = "fp64")]
    #[inline]
    fn float_take_f64(&mut self) -> f64 {
        #[cfg(feature = "value64")]
        {
            let bits = self.core.acc;
            self.core.acc = 0;
            f64::from_bits(bits)
        }
        #[cfg(not(feature = "value64"))]
        {
            let bits = (u64::from(self.core.acc) << 32) | u64::from(self.acc_lo);
            self.core.acc = 0;
            self.acc_lo = 0;
            f64::from_bits(bits)
        }
    }

    #[cfg(feature = "fixlen")]
    fn step_fixlen_val<V: Visitor>(&mut self, byte: u8, visitor: &mut V) -> Result<()> {
        self.float_push(byte);
        self.fixlen_remaining -= 1;
        if self.fixlen_remaining != 0 {
            return Ok(());
        }

        // `FixlenVal` is only ever entered for a float subtype whose width
        // `on_fixlen_len` has already validated, so there is no third case to
        // reject here — and no unreachable error path to carry.
        match self.core.fixlen_type {
            #[cfg(feature = "fp64")]
            FixlenType::Fp64 => {
                let v = self.float_take_f64();
                visitor.fp64(self.id, v);
            }
            _ => {
                let v = self.float_take_f32();
                visitor.fp32(self.id, v);
            }
        }

        // A float array's next element reuses the width its `fixlen_word`
        // declared once for all of them (§4.8).
        if self.advance_after_element() {
            self.fixlen_remaining = self.fixlen_total;
        }
        Ok(())
    }

    #[cfg(feature = "array")]
    fn on_array_count<V: Visitor>(&mut self, count: Unsigned, visitor: &mut V) -> Result<()> {
        // §4.8 step 1: the *format* ceiling is enforced here, on the count word,
        // whatever the element subtype turns out to be — and nothing is sized or
        // announced on the strength of a count that fails it.
        if count > ARRAY_MAX {
            return Err(Error::InvalidMsg);
        }
        let count = count as usize;

        // A fixlen array carries a second header word, the `fixlen_word`, and
        // its element subtype only becomes known there (§4.8 step 2). The array
        // is therefore *not* announced here: `on_fixlen_len` fires
        // `array_begin` once it has the subtype, so a consumer can decide the
        // field is skippable (§7.3) before applying any schema bound to `count`.
        // This holds for `count == 0` too — an empty fixlen array still carries
        // its word, so an empty fp32 stays distinct from an empty fp64 — and it
        // is what makes a message truncated *between* the two words INCOMPLETE
        // rather than judged on the count alone.
        #[cfg(feature = "fixlen")]
        if self.core.array_kind == ArrayKind::Fp32 {
            self.array_remaining = count;
            self.core.state = State::FixlenArrayLen;
            return Ok(());
        }

        // An integer array's header is complete at the count word: there is no
        // second word, so the array is announced right away, as before.
        visitor.array_begin(self.id, self.core.array_kind, count);

        // A zero-count integer array is exactly `[ header ][ count = 0 ]` and
        // resumes at the next field (§4.7).
        if count == 0 {
            self.core.state = State::Idle;
            return Ok(());
        }

        self.array_remaining = count;
        // Only the two integer kinds can reach this point; a fixlen array
        // returned above.
        self.core.state = if self.core.array_kind == ArrayKind::Signed {
            State::VarintSigned
        } else {
            State::VarintUnsigned
        };
        Ok(())
    }
}
