<p align="center"><img src="assets/sofabuffers_logo.png" alt="SofaBuffers" height="140"></p>

# SofaBuffers

<b>Structured Objects For Anyone</b><br>
<i>... so optimized, feels amazing.</i>

[Would you like to know more?](https://github.com/sofa-buffers)

## SofaBuffers Rust library (`no_std`)

[![CI](https://github.com/sofa-buffers/corelib-rs-no-std/actions/workflows/ci.yml/badge.svg)](https://github.com/sofa-buffers/corelib-rs-no-std/actions/workflows/ci.yml)
[![Coverage](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fsofa-buffers%2Fcorelib-rs-no-std%2Fbadges%2Fcoverage.json)](https://github.com/sofa-buffers/corelib-rs-no-std/actions/workflows/ci.yml)
[![Docs](https://img.shields.io/badge/docs-GitHub%20Pages-1f7feb)](https://sofa-buffers.github.io/corelib-rs-no-std/)

[GitHub repository](https://github.com/sofa-buffers/corelib-rs-no-std)

A `#![no_std]`, **heap-free**, **streaming** Rust implementation of the
SofaBuffers (*Sofab*) serialization format. It runs on any platform, from tiny
microcontrollers to servers: `#![forbid(unsafe_code)]`, allocates nothing, and
keeps every byte of state in caller-provided buffers and structs — so it links
into firmware where an allocator (and the `std`-based
[`corelib-rs`](https://github.com/sofa-buffers/corelib-rs)) cannot go.

### Requirements

Rust **1.70+** (MSRV), edition 2021, stable. Builds on any target, including
bare-metal `thumbv6m` / `thumbv7em` / `riscv32imc`. The optional `heapless09`
feature needs Rust **1.88+** (heapless 0.9's own minimum); every build without it
keeps the 1.70 floor.

### Dependencies

None at runtime by default — only `core` (no `alloc`). The two optional
container features below are the exception: `heapless` pulls in the `heapless`
crate (0.8), `heapless09` pulls in `heapless` 0.9, `alloc` links the `alloc`
crate. `libc` and `serde_json` are
`dev-dependencies` for benchmarks and the test suite.

### Packaging

The crates.io package is `sofa-buffers-corelib-no-std`; the compiled crate you
`use` is `sofab`.

```bash
cargo add sofa-buffers-corelib-no-std
```

### Feature flags

Every capability is **on by default**. The features positively *enable* wire
types; turn them off (`default-features = false`, then re-enable what you need)
to shrink the binary.

> **A disabled feature removes the wire construct, not just the storage.**
>
> - The construct becomes **unparseable**: a message carrying it is
>   **`INVALID`** ([`Error::InvalidMsg`]), not skipped and not ignored.
> - **Interop narrows to peers that never send it, in any field.** An id your
>   schema does not know still has to be parsed to be stepped over, so a peer
>   that adds an unrelated `array` field invalidates the whole message for an
>   `array`-less build. Forward compatibility with a growing schema needs the
>   feature left **on**.
> - **Fields before the rejection have already reached your [`Visitor`].** On
>   `Err(Error::InvalidMsg)` discard what you collected; `INVALID` is terminal
>   until a fresh [`IStream::new`].
>
> None of this applies to `value64`, which narrows the value *type* rather than
> removing a construct; see its own note below.

[`Error::InvalidMsg`]: https://sofa-buffers.github.io/corelib-rs-no-std/sofab/enum.Error.html
[`IStream::new`]: https://sofa-buffers.github.io/corelib-rs-no-std/sofab/struct.IStream.html#method.new

| Feature | Default | Enables |
|---------|:------:|---------|
| `fixlen` | ✅ | fp32, fp64, string, blob (`FIXLEN` / `FIXLENARRAY`) |
| `array` | ✅ | array fields (`VARINTARRAY_*`, `FIXLENARRAY`) |
| `sequence` | ✅ | nested sequences (`SEQUENCE_START` / `END`) |
| `fp64` | ✅ | 64-bit floats (implies `fixlen`) |
| `value64` | ✅ | 64-bit scalar value type (`u64`/`i64`); disable for 32-bit (`u32`/`i32`) |
| `heapless` | — | `sofab::seq::SeqVec` for heapless 0.8's `heapless::Vec<T, N>` — no wire code, no allocator |
| `heapless09` | — | `sofab::seq::SeqVec` for heapless 0.9's `heapless::Vec<T, N, LenT>` — no wire code, no allocator; needs Rust 1.88 |
| `alloc` | — | `sofab::seq::SeqVec` for `alloc::vec::Vec<T>` — no wire code; needs a global allocator |

> **`heapless` (0.8) or `heapless09`:** RustSec lists soundness advisories against
> heapless 0.8, and no 0.8 release fixes them; `heapless09` requires 0.9.4, which
> does. This crate uses only `heapless::Vec` and `heapless::String`, but the
> version you pin is also the one the rest of your project gets for every other
> heapless type. Use `heapless` only when your compiler is older than 1.88 or
> your project cannot move yet.

```toml
# Smallest build: integers only, 32-bit values. The crate is still `sofab`.
sofa-buffers-corelib-no-std = { version = "0.13", default-features = false }
```

> **`value64` side effects.** Turning it off shrinks 64-bit varint math
> (smaller and faster on 32-bit MCUs) and changes four things:
> - **Wire compatibility:** the format is width-agnostic, so messages whose values
>   all fit in 32 bits stay byte-identical and interoperable. A value beyond the
>   32-bit range from a 64-bit peer is **rejected** as malformed (`Error::InvalidMsg`),
>   never silently truncated.
> - **ABI:** the value types appear in public signatures, so 32-bit and 64-bit
>   builds are **not** ABI-compatible.
> - **Field ids:** the field-id range shrinks, since the field header is a varint
>   of `(id << 3) | type` accumulated in the value type. `sofab::ID_MAX` **is**
>   that range: it reads **`2^29 − 1`** (`0x1FFF_FFFF`) in this mode rather than
>   the 64-bit `2^31 − 1`, mirroring the `SOFAB_ID_MAX` redefinition in a
>   `SOFAB_DISABLE_INT64_SUPPORT` build of the C reference. The encoder
>   **rejects** an id above it with `Error::Argument`, never truncating it onto
>   the wire, and the decoder rejects a header carrying one as `InvalidMsg`.
> - **Conformance:** the shipped test vectors include 64-bit values and won't
>   decode in this mode.

(Array element widths are compile-time type parameters, so an invalid element
size is unrepresentable.)

#### Wrapper-array containers (`heapless`, `heapless09`, `alloc`)

These are not wire features and narrow nothing. `sofab::seq` is the support
layer generated code calls to grow a wrapper array (MESSAGE_SPEC §5.1):
`place_elem` puts a `string` / `blob` element at its id, `reserve_elem` makes the
slot a `struct` / `union` / nested element is routed into, `reserve_row`
reserves and empties a matrix row, and `check_index` / `check_len` are the
comparisons alone. Each fills a gap with the element default and checks the id
**before** it grows anything. The bound is passed in: `seq::Bound::Schema(n)` for
the schema's `count` / `maxlen` (a breach is `InvalidMsg`), `seq::Bound::Cap(n)`
for a receiver cap on a field the schema leaves open (a breach is
`LimitExceeded`). The crate holds no cap of its own.

The helpers are generic over the destination through the `seq::SeqVec` trait.
The trait, the helpers and the comparisons are always compiled in; each
container feature only adds one ready-made `SeqVec` impl:

| Features on | `SeqVec` is implemented for |
|-------------|-----------------------------|
| none | nothing built in: implement `SeqVec` for a container of your own |
| `heapless` | heapless 0.8's `heapless::Vec<T, N>`: the fixed-capacity storage of sofabgen `rust.allow_dynamic: false` with `rust.heapless: "0.8"` |
| `heapless09` | heapless 0.9's `heapless::Vec<T, N, LenT>`: the same storage when the crate depends on heapless 0.9 (sofabgen's default) |
| `alloc` | `alloc::vec::Vec<T>`: the storage of sofabgen `rust.allow_dynamic: true` |

The features combine freely; each one adds its impl and nothing else. A
`heapless::Vec` of 0.8 and one of 0.9 are different types, so the heapless
feature has to match the major the crate's own `heapless` dependency names.
A full `heapless::Vec` refuses with `Error::Argument` and grows by nothing —
never a truncated array. sofabgen turns on exactly the feature its generated
storage needs.

#### Float-array equality (`sofab::floats`)

`floats::bits_equal_f32` / `bits_equal_f64` compare two float slices the way a
default check needs: equal iff the lengths match and every element has the same
IEEE-754 bit pattern. `-0.0` differs from `0.0`, and a NaN equals only a NaN with
the identical payload; IEEE `==` is never used. Generated code calls them with
the field array and the constant default (both as slices). They are plain `core`
functions: no allocation, no panic, no `unsafe`, and no code in the image unless
called (`bits_equal_f32` needs `fixlen`, `bits_equal_f64` needs `fp64`).

#### Verifying the build configuration

The wire types are compile-time switches, so assert the ones your application
depends on with the [`require!`] macro; a missing capability fails the build:

```rust
// Compile error unless this `sofab` was built with fp64 + array support and 64-bit values.
sofab::require!(fp64, array, value64);
```

Accepted capabilities: `fixlen`, `array`, `sequence`, `fp64`, `value32`,
`value64`. The same information is available as constants in [`sofab::config`]
(`FIXLEN`, `ARRAY`, `SEQUENCE`, `FP64`, `VALUE_BITS`) for `const` assertions or
logging.

[`require!`]: https://sofa-buffers.github.io/corelib-rs-no-std/sofab/macro.require.html
[`sofab::config`]: https://sofa-buffers.github.io/corelib-rs-no-std/sofab/config/index.html

## Why this design

| Goal | How |
|------|-----|
| No allocator | All state lives in caller buffers/structs; nothing is boxed. |
| No `unsafe` | `#![forbid(unsafe_code)]`; endianness via `to_le_bytes`/`from_le_bytes`. |
| Streaming **out** | [`OStream`] writes a small caller buffer and calls a [`Flush`] sink when it fills. |
| Streaming **in** | [`IStream`] is a byte-at-a-time state machine; large payloads arrive in pieces. |
| Reserve-offset | `OStream::with_offset` leaves room for a lower-layer header (saves a copy). |
| Small footprint | Cargo features drop whole code paths; `opt-level="z"`, LTO, `panic="abort"`. |

## String validity (strict UTF-8)

A `string` field is UTF-8. Rust's `str`/`String` is a Unicode string type, so
this port is **always strict**: the `SOFAB_STRICT_UTF8` option is a **no-op
here, pinned ON**, and no validator primitive is exposed.

- **Encode.** `OStream::write_str` takes `&str` and is the only door to a
  `string` field; the byte-taking `write_fixlen(id, bytes, subtype)` — which
  exists for `fp32` / `fp64` / `blob` — refuses `FixlenType::Str` with
  `Error::Argument` before a byte reaches the buffer. Validate bytes you believe
  are text with `core::str::from_utf8` and pass the `&str`; put bytes that are
  *not* text in a `blob` (`write_blob`).
- **Decode.** The corelib hands a `string` field's **raw bytes** to
  `Visitor::string` and never builds a `str`/`String`; generated code
  materializes it with `core::str::from_utf8`, turning invalid bytes into
  `Error::InvalidMsg` (the `INVALID` decode outcome). Invalid UTF-8 is
  **rejected, never replaced** with `U+FFFD` or truncated. Embedded `U+0000` is
  valid UTF-8 and round-trips byte-exact. std (`corelib-rs`) and `no_std` agree.

The shared `invalid_utf8` negative vectors in `assets/test_vectors.json` are
exercised by `tests/utf8_tests.rs` in both directions (needs the default
`fixlen` feature): their `decode_outcome` (`invalid`) against the decode path,
their `encode_outcome` (`invalid_argument`) against
`write_fixlen(.., FixlenType::Str)`.

## Floats and NaN

Floats keep their exact bits on the wire, `-0.0`, infinities and subnormals
included. The one exception is NaN, which is one value with one encoding:

- **Encode.** Every NaN, whatever its sign, kind or payload, is written as
  `0x7FC00000` (`fp32`) or `0x7FF8000000000000` (`fp64`). This holds for scalars
  and array elements, and for a float payload passed as bytes to
  `write_fixlen(id, bytes, subtype)`. Bits stored inside a NaN do not survive
  encoding; carry them in an integer or a `blob`.
- **Decode.** Every NaN pattern is accepted and reaches `Visitor::fp32` /
  `Visitor::fp64` as a NaN. Do not rely on its sign or payload.

## Usage

The codec has four use cases — serialize a message that fits in one buffer,
serialize one too large for the buffer (streamed out in chunks), deserialize a
whole message, and deserialize one arriving in chunks — plus the generated-code
path that wraps them. All run allocation-free on caller-owned buffers.

### Serialize

`OStream::new` borrows a caller-owned, fixed-capacity buffer big enough for the
whole message; write fields, then read the byte count.

```rust
use sofab::OStream;

let mut buf = [0u8; 64];                 // caller-owned, fixed capacity
let used = {
    let mut os = OStream::new(&mut buf); // borrows buf for its lifetime
    os.write_unsigned(1, 42).unwrap();
    os.write_signed(2, -7).unwrap();
    os.write_str(3, "hi").unwrap();
    os.bytes_used()
};
let wire = &buf[..used];
```

### Serialize stream

Give `OStream` a tiny window and a `Flush` sink (any `FnMut(&[u8])`, or a manual
`impl Flush` on bare metal); when the window fills it drains to the sink, so the
produced message can be far larger than RAM.

```rust
use sofab::OStream;

let mut scratch = [0u8; 16];                 // tiny window, not the whole message
let mut out = Vec::new();                     // or a UART / socket / flash page
{
    let mut os = OStream::with_flush(&mut scratch, 0, |chunk: &[u8]| {
        out.extend_from_slice(chunk);         // called every time the window fills
    })
    .unwrap();                                // rejects a window below MIN_OUTPUT_BUFFER
    for i in 0..1000u32 {
        os.write_unsigned(i, i as u64).unwrap();
    }
    os.flush();                               // push the final partial window
}
```

### Deserialize

Decoding is **push-based**: implement `Visitor` and the decoder calls back the
methods for the field kinds you care about; any method left at its default
(empty) body **skips** that field.

```rust
use sofab::{IStream, Status, Visitor, Id, Unsigned, Signed};

#[derive(Default)]
struct My { a: u64, b: i64 }
impl Visitor for My {
    fn unsigned(&mut self, id: Id, v: Unsigned) { if id == 1 { self.a = v; } }
    fn signed(&mut self, id: Id, v: Signed)     { if id == 2 { self.b = v; } }
    // string(), blob(), fp32(), array_begin(), sequence_begin(), ... as needed
}

let mut sink = My::default();
assert_eq!(IStream::new().feed(wire, &mut sink), Ok(Status::Complete));
```

### Deserialize stream

`IStream` resumes at any byte boundary, so feed it arbitrarily small chunks as
they arrive off the wire; string/blob payloads reach the visitor in pieces, each
`chunk` borrowing the bytes you fed.

Every `feed` returns the three-valued decode outcome of the bytes seen *so far*.
There is no `finish`/`finalize` step and no second status accessor — what `feed`
returns *is* the answer:

| outcome | how it arrives |
|---|---|
| the stream is at a **field boundary** (`COMPLETE`) | `Ok(Status::Complete)` |
| it stopped **mid-field** — feed the next chunk | `Ok(Status::Incomplete)` |
| the bytes are malformed regardless of what follows | `Err(Error::InvalidMsg)` |

`Incomplete` is **not** an error, so it rides the success arm next to `Complete`
and `?` propagates only what genuinely failed. End-of-input is the caller's
framing decision, so a whole-message caller requires the final outcome to be
`Ok(Status::Complete)`.

`InvalidMsg` is **terminal and latched**: an `IStream` that has reported it
reports it again from every later `feed`, without consuming the chunk or
delivering another field to your visitor, so the verdict does not depend on where
the chunk boundaries fall. To decode again after a malformed message, start a
fresh decoder (`IStream::new()`).

```rust
use sofab::{IStream, Status, Visitor, Id};

#[derive(Default)]
struct Len { total: usize }
impl Visitor for Len {
    fn blob(&mut self, _id: Id, total: usize, _offset: usize, chunk: &[u8]) {
        self.total = total;                   // `chunk` borrows the fed bytes
        let _ = chunk;                        // copy it out here if you need it later
    }
}

let mut sink = Len::default();
let mut is = IStream::new();
for piece in wire.chunks(4) {                 // one packet at a time, from any source
    match is.feed(piece, &mut sink) {
        Ok(Status::Complete) | Ok(Status::Incomplete) => {} // boundary or mid-field: keep feeding
        Err(e) => panic!("malformed: {e:?}"),               // INVALID: terminal
    }
}
```

### Sequence framing, and the hold-back window

A nested message is a **sequence**: `write_sequence_begin_lazy(id)` opens one and
a closer ends it. MESSAGE_SPEC §2 **omits a sequence-typed field whose value
equals its declared default**, and "not one child was written" is exactly that
condition, so the encoder **holds the header back**: the ids of the innermost
open sequences form a pending run, the first field write emits the whole run
outermost-first, and the closer decides what an empty one does.

| call | effect |
|------|--------|
| `write_sequence_begin_lazy(id)` | open a scope, hold its header back (no bytes, no allocation) |
| `write_sequence_end()` | got no content → **drop it**, header and end marker both |
| `write_sequence_end_keep()` | emit the run *and* the end marker, so an empty sequence still reaches the wire as `begin`+`end` |

Which closer to use is a **static** property of the position in the schema, not
of the value: `end` for a `struct`/`union` field and for an array *wrapper*;
`end_keep` for a wrapper-array **element**, whose presence is what carries a
dynamic array's length (§5.1), and for an array field that must encode
"explicitly empty" against a non-empty declared default. Getting it wrong is not
symmetric: `end_keep` where `end` would do costs one non-canonical empty frame
that every decoder normalizes away, while the reverse silently changes an
array's decoded length.

Both closers require a sequence to actually be open; closing one too many is
`Error::Argument`, writes nothing and changes no state.

```rust
let mut buf = [0u8; 32];
let mut os = sofab::OStream::new(&mut buf);
os.write_sequence_begin_lazy(1).unwrap();   // a struct field that stays all-default
os.write_sequence_end().unwrap();
assert_eq!(os.bytes_used(), 0);             // omitted entirely: zero bytes
```

**The bound: `LAZY_SEQ_DEPTH = 8`.** The pending run lives in a fixed array
inside `OStream`. CORELIB_PLAN §6 lets a **heap-free profile** bound the run,
provided it documents the bound:

- Up to **8** nested sequences are held back, and an all-default one at any of
  those depths is **omitted** — the canonical §2 encoding.
- Open a 9th while eight are pending and the encoder **commits the run and frames
  that sequence eagerly**. An all-default sequence beyond the window keeps its
  empty `begin`+`end` frame: well-formed, decoding to the same value, just not
  canonical. Ports that can allocate (`corelib-rs` and the rest) hold back to the
  full `MAX_DEPTH` and are canonical at every depth.
- `MAX_DEPTH` (255) is unaffected: it still bounds the nesting itself, and
  exceeding it is `Error::Argument`.

The window costs RAM: on Cortex-M0 the pending array grows `OStream` from
**12 B to 48 B** (`4 * LAZY_SEQ_DEPTH` plus the depth and count) — see the RAM table under
[Footprint](#footprint), where the `sequence`-enabled rows carry exactly that
cost.

The value is **not configurable**: `sofab::LAZY_SEQ_DEPTH` is a public constant to
read and test against, but no Cargo feature, `cfg` or environment variable
changes it. Editing it in a patched or vendored copy changes which bytes the
encoder emits, so the window tests in
[`tests/ostream_tests.rs`](tests/ostream_tests.rs) have to be re-stated with it.

**If the buffer runs out while a run is committing.** Held-back ids are encoder
state, not buffer content, so no flush can split a run *before* it commits. One
can land in the middle of one; with a `Flush` sink the bytes go to the sink and
the run carries on. Without a sink the same point is `Error::BufferFull`,
possibly *between* two headers of a single run, and the encoder then **keeps the
ids it did not emit**, still as the innermost pending suffix. Install a bigger
buffer with `buffer_set` and retry the failed write: it resumes at the cut. No
writer here is atomic on failure, so a cut that falls *inside* a multi-byte
header (id > 15), or inside any other varint, still leaves a partial message
behind. What is guaranteed is the structural half: a run never silently drops a
`SEQUENCE_START` whose `SEQUENCE_END` still gets written.

### Code generator

The common real use is a schema compiled by **`sofabgen`** into typed structs
that drive this runtime into fixed caller storage. Generated code carries both
paths: the one-shot `encode` / `decode` helpers, and the streaming
`serialize` / `decoder()` pair the helpers are built on — the one to use when
the message is larger than the buffer, or arrives in chunks. This crate ships
the *runtime*; generated code calls it like this hand-written stand-in:

```rust
use sofab::{Flush, Handoff, IStream, Id, OStream, Result, Signed, Status, Visitor};

// generated by: sofabgen --lang rust (no_std profile)
#[derive(Default)]
struct Point {
    x: i64,
    y: i64,
}

impl Point {
    /// Worst-case encoded size, so a caller can size its buffer at compile time.
    const MAX_SIZE: usize = 22;

    // --- streaming out: write the fields into any output stream --------------
    fn serialize<'b, F: Flush, H: Handoff<'b>>(&self, os: &mut OStream<'b, F, H>) -> Result<()> {
        os.write_signed(1, self.x)?;
        os.write_signed(2, self.y)
    }

    // --- one-shot: a thin wrapper over the streaming pair --------------------
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut os = OStream::new(buf);
        self.serialize(&mut os)?;
        Ok(os.bytes_used())
    }

    // --- streaming in: the reader the caller feeds chunks to -----------------
    fn decoder() -> PointDecoder {
        PointDecoder::default()
    }

    /// One-shot decode. The status comes back **with** the value, because a
    /// truncated message is not an error and only the caller's framing decides
    /// whether `Incomplete` is acceptable.
    fn decode(bytes: &[u8]) -> Result<(Status, Self)> {
        let mut d = Point::decoder();
        let st = d.feed(bytes)?;
        Ok((st, d.value))
    }
}

// `deserialize` — the per-field hook the decoder calls.
impl Visitor for Point {
    fn signed(&mut self, id: Id, v: Signed) {
        match id {
            1 => self.x = v,
            2 => self.y = v,
            _ => {}
        }
    }
}

#[derive(Default)]
struct PointDecoder {
    istream: IStream,
    value: Point,
}

impl PointDecoder {
    /// Feed the next chunk. `Ok(Status::Incomplete)` means "more to come".
    fn feed(&mut self, chunk: &[u8]) -> Result<Status> {
        self.istream.feed(chunk, &mut self.value)
    }
    /// What has decoded so far; complete once `feed` returned
    /// `Ok(Status::Complete)`.
    fn value(&self) -> &Point {
        &self.value
    }
}

let mut buf = [0u8; Point::MAX_SIZE];
let n = Point { x: 3, y: 4 }.encode(&mut buf).unwrap();
let (st, got) = Point::decode(&buf[..n]).unwrap();   // st == Complete; got.x == 3, got.y == 4
```

## Memory handling

All storage is caller-supplied and nothing is ever boxed: **no allocation in
either direction.**

- **Encode ([`OStream`])** — writes into the caller's `&mut [u8]`, borrowed for
  the stream's lifetime; each `write_*` copies into it immediately. Buffer full
  → `Error::BufferFull`, or drained via the [`Flush`] sink.
- **`MIN_OUTPUT_BUFFER` = 1** — the smallest buffer this port accepts **for
  streaming**, i.e. one installed *together with* a `Flush` sink. No atomic unit
  has to land contiguously here, so a message of any size streams through a
  one-byte window and produces bytes identical to the one-shot encoding. The
  constant binds `OStream::with_flush` and `OStream::buffer_set`, which require
  `buffer.len() - offset >= MIN_OUTPUT_BUFFER` and return `Error::Argument`
  **where the buffer is handed over**, never partway through a message. An
  out-of-range `offset` is rejected the same way on every installation path,
  including `OStream::with_offset`.
- **A buffer installed without a sink is subject to no minimum.** No flush can
  occur, so the buffer either holds the message or reports `Error::BufferFull` —
  size it from your message's worst case and it stays exact (a two-byte message
  encodes into a two-byte buffer).
- **A mid-stream `buffer_set` drains the outgoing buffer first — when a sink is
  installed.** The swap consumes the buffer being replaced, so the bytes written
  into it since the last flush reach the sink at the swap, before the new buffer
  takes over: swapping buffers between fields emits exactly the one-shot bytes.
  The new installation's `offset` is where writing resumes, so each unit re-arms
  its own framing-header room. **With no sink nothing is drained** — the caller
  still owns the buffer it handed over and concatenates the pieces itself, which
  is what the `Error::BufferFull` recovery (install a bigger buffer, retry the
  failed write) relies on.
- **A returning callback says whether it copied or took the buffer.** Returning
  **without** installing anything means the sink copied: the active buffer stays
  active and the encoder resumes writing into it at offset `0`. A sink that
  **takes** the buffer — hands it to a transport, queues it for an asynchronous
  write, gives it to DMA — must install a replacement before it returns. Inside a
  callback the encoder is mutably borrowed by the call that invoked the sink, so
  `buffer_set` is out of reach; the sink installs through a **`Handover`**
  channel instead, which the caller creates, passes to `OStream::with_handover`
  and shares with the sink:

  ```rust
  use sofab::{Handover, OStream};

  let mut first = [0u8; 64];
  let mut spare = [0u8; 64];
  let mut pool: Vec<&mut [u8]> = vec![&mut spare];
  let handover = Handover::new();
  {
      let mut os = OStream::with_handover(&mut first, 4, |packet: &[u8]| {
          transport.start_send(packet);                    // takes the buffer
          handover.install(pool.pop().unwrap(), 4).unwrap();// replacement + header room
          if let Some(done) = handover.taken() {           // the one we took
              pool.push(done);                             // recycle it
          }
      }, &handover).unwrap();
      os.write_unsigned(1, 42).unwrap();
      os.flush();
  }
  ```

  `Handover::install` is checked like every other installation — offset in range,
  `buffer.len() - offset >= MIN_OUTPUT_BUFFER`, `Error::Argument` **where the
  buffer is handed over** — and the installed buffer's `offset` is where writing
  resumes. `Handover::taken()` hands back the buffer the encoder stopped writing
  into, so a pool can recycle it; the channel holds one retired buffer, so
  reclaim it in every callback.

  `OStream::with_flush` (and the sink-less `OStream::new`) keeps a zero-sized
  `NoHandoff`, so `size_of::<OStream>()` and the flash footprint are unchanged on
  streams that never take a buffer.
- **No pass-through.** This port never hands a sink memory that is not the
  installed output buffer; a `string`/`blob` run is copied through the buffer
  like anything else, however large it is, so a sink may assume every slice it
  receives points into the buffer it installed and may always install a
  replacement.
- **Decode ([`IStream`] + [`Visitor`])** — reads the caller's `&[u8]`, borrowed
  only for the `feed` call. No wire value sizes an allocation: the decoder holds
  a fixed `IStream` struct (one 8-byte fp accumulator) and there is no
  library-owned accumulator for a field that straddles chunks. Your `Visitor`
  decides where every field lands.
- **Nothing outlives the callback.** Every decoded value reaches you **through
  the callback** — scalars by value, a string/blob as `(total, offset, chunk)`
  where `chunk: &[u8]` is a slice of **the bytes you fed**. It is valid **only
  until that callback returns**: copy out anything you keep. There is no other
  route, no payload position to read afterwards, and no value that stays valid
  until the next `feed`; feeding the whole message in one call changes none of
  it. The borrow is compiler-checked, so a value that tried to outlive the call
  does not build.
- **`PayloadAcc<N>` is the helper layer, not the codec.** It reassembles a
  payload torn across chunks into `N` bytes of *caller* storage — no allocator,
  the whole payload handed back on the chunk that completes it, borrowed
  straight from the input when the field arrived whole and fits. A payload
  larger than `N` is `Error::Argument` (a destination too small, not a broken
  message), the same answer whole or split. No decode path calls it: it ships
  here so every generated crate need not re-emit it.

| | Encoder ([`OStream`]) | Decoder ([`IStream`] + [`Visitor`]) |
|---|---|---|
| Buffer | caller's `&mut [u8]`, borrowed for the stream's lifetime | caller's `&[u8]`, borrowed only for the `feed` call |
| Allocation | none, ever | none, ever (state in the fixed `IStream` struct) |

## Build & test

```bash
cargo build --all-features       # every feature enabled
cargo test --all-features        # unit + integration + doctests
```

Prove the crate is genuinely `no_std` / heap-free by building for a bare-metal
target with no host `std`:

```bash
rustup target add thumbv7em-none-eabihf
cargo build --lib --all-features --target thumbv7em-none-eabihf
```

Integration tests live in `tests/`; `vectors_tests.rs` replays the shared
`assets/test_vectors.json` and is feature-aware. Every vector is encoded (whole
and through 1/3/7-byte flush buffers) and decoded (whole and one byte at a
time); the 58 vectors carrying `skip_ids` additionally run the **skip**
scenario, in which a receiver leaves those ids unread at every nesting level —
a skipped sequence id drops the whole sub-sequence — and every remaining field
must still decode to its exact value with the message fully consumed. That
scenario runs whole, byte-at-a-time, and once per *two-way split* of the
message, so every skipped construct is cut at every byte inside it; the split
sweep is the one feed shape that makes the decoder resume a half-read construct
and then keep consuming in the same call. The suite prints, per scenario, how
many vectors ran, how many `requires` gated out and how many checks that came
to; the Rust harness captures stdout for a passing test, so add `-- --nocapture`
to see it:

```bash
cargo test --test vectors_tests --all-features -- --nocapture
```

The file's `sequence_growth` block does **not** apply to this port: those cases
assert how a container grows as sequence-array elements arrive, and this profile
never grows one — it has no allocator, and every destination is fixed-capacity
caller storage — so the block is excluded rather than run. Line coverage is
measured by CI on every push with `cargo llvm-cov --all-features` and reported
by the **Coverage** badge above. To exercise the whole feature powerset, use
[`cargo-hack`](https://github.com/taiki-e/cargo-hack):

```bash
cargo hack --feature-powerset --no-dev-deps --exclude-features alloc,heapless,heapless09 clippy --lib -- -D warnings
cargo hack --feature-powerset --exclude-features alloc,heapless,heapless09 test \
  --test config_tests --test vectors_tests --test id_max_tests --test nan_tests
```

All of the above are the exact steps run in CI
([`.github/workflows/ci.yml`](.github/workflows/ci.yml)).

### Footprint profile: what a reduced build cannot consume

This crate is a footprint profile, so each build option below narrows what it
accepts from a conforming peer. Selecting them is [Feature flags](#feature-flags)
above; the numbers and the interoperability limit are here.

| Build option | What this build chooses | What a conforming peer may send that it cannot consume |
|---|---|---|
| `value64` **off** — 32-bit scalar width | values `0 .. 2³²−1` / `−2³¹ .. 2³¹−1`; `sofab::ID_MAX` = **2²⁹−1** (536 870 911) | any value outside those ranges, and any field id above 2²⁹−1: rejected as `Error::InvalidMsg` on decode and `Error::Argument` on encode, never truncated |
| `fixlen`, `array`, `sequence` or `fp64` **off** | the wire types that build carries | a message using a compiled-out wire type **in any field**, including an id the schema does not know: `Error::InvalidMsg`, because stepping over a construct needs the code the switch removed |
| hold-back window `LAZY_SEQ_DEPTH` = **8** (format `MAX_DEPTH` = 255) | fixed at 8 in every build; no feature, `cfg` or variable changes it | nothing — this one costs bytes, not messages: an all-default sequence nested deeper than 8 keeps its empty frame, which every decoder accepts and normalizes (MESSAGE_SPEC §2) |

Not varied: `FIXLEN_MAX` and `ARRAY_MAX` stay at the format ceiling
(2³¹−1) in every build, and strict UTF-8 is pinned ON (above). Conformance is
measured on the **full** build — CI runs the shared vectors under
`--all-features` as well as under each reduced configuration.

## Benchmarks

Three tools run the same reference workloads on the same data, printed in the
same format as every other `corelib-*` port:

```bash
cargo bench --bench perf     # per-op cost: HW cycles/op + MB/s
cargo bench --bench bench    # throughput in MB/s (MB = 1,000,000 bytes)
bash benches/run_callgrind.sh  # instructions/op (Ir) + message size per workload
```

The workloads, values and output grammar come from the family-wide benchmark
specification, and `bench` runs all four of its datasets —

| dataset | what it is there for |
|---|---|
| `u64 array (1000)` | `src[i] = i * 0x9E3779B97F4A7C15`, a compact scalar array spanning 1..10-byte varints |
| `typical message` | seven fields, ids 1–7, ~37 bytes — the small-message case |
| `blob 1MB` | one unbounded `blob` field, 1,000,000 payload bytes (1,000,005 encoded), driven three ways: **one-shot** into a hand-sized buffer with no sink, **streaming** through a 4096-byte buffer with a flush sink, and **decoded** from 4096-byte chunks |
| `composite` | 956 bytes covering what the flat three miss: a 64-element wrapper array, 320 bytes of 1/2/3/4-byte UTF-8, nesting at depth 3, a field equal to its default (so the encoder must *omit* it), and a two-byte field header. Decoded twice — normally, and with every field skipped |

— and `170` / `1,000,005` / `956` are cross-port parity checks: both tools exit
non-zero if their message sizes miss them. What each row *does* is asserted in
the ordinary test job (`tests/bench_workloads_tests.rs`) and re-checked by the
bench binary itself before it times anything.

**The `blob 1MB` rows are not a statement about this port's speed** — five of its
bytes are metadata and a million are payload, so its MB/s is memory bandwidth.
Read the rows against each other instead: the one-shot/streaming gap is the cost
of the divisible-run path, and on this port it is the widest thing in the suite
under `Ir/op` (~0.2 instructions per byte against ~11), the per-byte "is the
buffer full?" test that lets `MIN_OUTPUT_BUFFER` be **1** here. In MB/s the
one-shot row gives most of that back.

The first two tools take a few seconds (a ~1 s CPU-time loop per workload) and
both run in CI (the `Bench tools` job).
[`benches/run_callgrind.sh`](benches/run_callgrind.sh) is the machine-independent
one: it builds the bench binary, runs each workload once under Callgrind with
collection toggled on the `run_<workload>` symbol, and prints a table of
instructions retired per op (`Ir/op`, lower is better) next to the encoded
message size. It needs `valgrind` on `PATH` and is slow, but its numbers do not
depend on clock speed or scheduling. It uses the `bench` binary's single-workload
mode: `bench encode_typical` performs exactly one op and prints its size. Cargo's
own flags (`--bench`, `--nocapture`, …) are ignored when looking for a workload
name, so `cargo bench` still prints the full table.

**Instruction counts without the script.** Two environment variables make `perf`
measurable the same way, and change nothing otherwise: `SOFAB_PERF_ONLY`
(`encode` / `decode` / `encode_u64` / `decode_u64`) runs a single workload, and
`SOFAB_PERF_ITERS=N` replaces the adaptive ~1 s loop with exactly N iterations.
Run at two N and difference the totals — start-up and warm-up cancel:

```bash
cargo bench --bench perf --all-features --no-run   # prints the binary path
for n in 20000 120000; do
  SOFAB_PERF_ONLY=encode SOFAB_PERF_ITERS=$n \
    valgrind --tool=callgrind --callgrind-out-file=/dev/null <binary>
done                       # per-op Ir = (Ir(120000) - Ir(20000)) / 100000
```

### Footprint

`tools/footprint.sh` measures the library's **flash** and **RAM** footprint by
linking a `no_std` staticlib that exercises the full encode + decode API with the
release profile (`opt-level="z"`, fat LTO, `panic="abort"`) and `--gc-sections`.
CI runs it on every push.

```bash
tools/footprint.sh                             # Cortex-M0  (thumbv6m-none-eabi, default)
tools/footprint.sh thumbv7em-none-eabihf       # Cortex-M4F
tools/footprint.sh riscv32imc-unknown-none-elf # RISC-V 32 (RV32IMC)
```

**Flash** (`.text + .data`). The library defines no statics, so `.data`/`.bss`
are zero and flash equals `.text`:

| Configuration | Cortex-M0 | Cortex-M4F | RISC-V 32 |
|---------------|----------:|-----------:|----------:|
| **MIN** — integers only, 32-bit (`default-features = false`) | **608 B** | **646 B** | **790 B** |
| integers only, 64-bit (`value64`) | 858 B | 954 B | 886 B |
| `+ sequence` (64-bit) | 1 142 B | 1 250 B | 1 304 B |
| `+ array` (64-bit) | 1 118 B | 1 242 B | 1 212 B |
| `+ fixlen` (fp32 / str / blob, 64-bit) | 1 065 B | 1 131 B | 1 349 B |
| all wire types, 32-bit | 1 919 B | 1 867 B | 2 397 B |
| **MAX** — all wire types, 64-bit (default) | **2 019 B** | **2 005 B** | **2 577 B** |
| generated-shape visitor (MAX) | 3 959 B | 3 905 B | 5 013 B |

Measured with Rust 1.101. On the two Arm targets that compiler links a second
copy of its zero-fill helper (154 B on Cortex-M0, 196 B on Cortex-M4F) into the
three 64-bit rows without `fixlen`; subtract it to compare them with the others.

Writing every NaN [in its one encoding](#floats-and-nan) is part of the float
rows: about 90 B of the **MAX** row on Cortex-M0, 16 B with `fp32` alone, and
nothing in a build without `fixlen`.

The `sequence` rows carry the lazy-framing machinery of MESSAGE_SPEC §2 (the
hold-back run, [above](#sequence-framing-and-the-hold-back-window)): about 140 B
of flash on Cortex-M0 over an eager `begin`/`end` pair, plus the pending array's
RAM in the table below. 60 B of that is `commit_pending`, which drops an id from
the run only once its header has reached the buffer, so a `BufferFull` in the
middle of one keeps the ids it did not emit.

The codec spans **≈0.6 KiB** (integer-only, 32-bit) to **≈2.0 KiB** (every wire
type, 64-bit) of flash on Cortex-M0; disabling `value64` removes ~5% (every wire
type) to ~14% (integers only) of the code by halving every varint operation. The
integers-only figure leaves out the second zero-fill copy noted above; with it,
the table shows 29%. Neither width links a double-word shift
helper (`__aeabi_llsl` / `__ashldi3`): the decoder's one variable-count 64-bit
shift is composed from 32-bit halves on 32-bit targets. The decoder carries no
panic paths (all bounds are proven in-bounds), so the whole codec links without
`core::panicking`.

The **generated-shape visitor** row measures the same MAX build against a
visitor mirroring sofabgen output (location stack, per-`(location, id)`
dispatch, fixed-array fills, str/blob accumulation) instead of the tiny probe
sink. Size changes must hold on this row, not just the probe-sink rows.

**RAM.** There is no heap and no static RAM — the only runtime state is the
caller-provided `IStream` (decoder) and `OStream` (encoder), usually stack
allocated. Sizes are identical across these 32-bit targets:

| Configuration | `IStream` | `OStream` | total |
|---------------|----------:|----------:|------:|
| **MIN** — integers only, 32-bit | 12 B | 12 B | **24 B** |
| integers only, 64-bit | 24 B | 12 B | 36 B |
| `+ sequence` (64-bit) | 24 B | 48 B | 72 B |
| `+ array` (64-bit) | 24 B | 12 B | 36 B |
| `+ fixlen` (64-bit) | 32 B | 12 B | 44 B |
| all wire types, 32-bit | 32 B | 48 B | 80 B |
| **MAX** — all wire types, 64-bit (default) | 32 B | 48 B | **80 B** |

The decoder state is held at **32 bytes or less** in every configuration, which
is a flash figure as much as a RAM one: a larger `IStream` makes the compiler
link a zero-fill helper (`__aeabi_memclr8`, about 150 B on Cortex-M0) to
initialize it, while the builds with `fixlen` use inline stores. Whether a
smaller state without `fixlen` also avoids the helper depends on the compiler;
see the note below the flash table.

The `sequence` rows are where `OStream` grows from 12 B to 48 B: the
`LAZY_SEQ_DEPTH`-slot hold-back array
([above](#sequence-framing-and-the-hold-back-window)), `4 * 8` bytes of ids plus
two 16-bit counters (open depth and held-back count). It is the only per-stream cost of omitting all-default sequences and
is fixed at build time.

### Choosing between the two Rust corelibs

SofaBuffers ships **two** Rust cores with the same wire format and the same
encoder/decoder API:

- **`corelib-rs-no-std`** (this crate) — `#![no_std]`, no allocator, fixed
  caller buffers, size-optimized profile. For **microcontrollers and
  footprint-constrained firmware**. In the multi-language arena it runs at
  roughly **1.4× micropb** per-message throughput while fitting a bare-metal
  Cortex-M image of about **6.9 KB flash versus micropb's ~8.4 KB**.
- **[`corelib-rs`](https://github.com/sofa-buffers/corelib-rs)** — the `std`
  port, `opt-level = 3`, allocates freely (owned `String`/`Vec`, one-shot
  `decode()`). For **servers and desktops** wanting maximum throughput and
  ergonomic ownership; roughly **1.4× prost** per-message throughput.

| | `corelib-rs-no-std` (this crate) | `corelib-rs` (`std`) |
|---|---|---|
| Target | microcontrollers → servers | desktop / server |
| `std` / allocator | neither (`#![no_std]`, no `alloc`) | requires `std` |
| Buffers | caller-owned fixed capacity | library-allocated (`String`/`Vec`) |
| Decode model | push to a `Visitor`; a `chunk` borrows your input for the callback | owning one-shot `decode()` |
| Release profile | `opt-level = "z"`, LTO, `panic = "abort"` | `opt-level = 3`, LTO |
| Optimized for | small `.text` + zero heap | raw throughput |
| Arena result | ~1.4× micropb throughput; ~6.9 KB Cortex-M flash | ~1.4× prost throughput |

Both crates run the identical `perf` and `bench` tools. In the multi-language
[arena](https://github.com/sofa-buffers/arena) (best-of-5, encode+decode roundtrip
of the same 434 B message) the size-tuned `no_std` build trails the speed-tuned
`std` build by roughly 2×:

| Workload | `no_std` MB/s | `std` MB/s | `std` faster |
| --- | ---: | ---: | ---: |
| typical message — encode + decode roundtrip (434 B) | 158.6 | 341.1 | 2.15× |

Pick this crate for embedded and footprint, where the `std` crate cannot build at
all; pick `corelib-rs` for servers and throughput.
