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

A `#![no_std]`, **heap-free**, **streaming** Rust implementation of the SofaBuffers
(*Sofab*) serialization format for microcontrollers and firmware. Messages of any size are
written and read through small buffers, and the bytes are identical to every other
SofaBuffers library.

It is the runtime for **generated code**: [`sofabgen`](https://github.com/sofa-buffers/generator) emits one type per
message that calls the primitives here. The wire format is specified in the [SofaBuffers documentation](https://github.com/sofa-buffers/documentation).

### Requirements

**Rust 1.70** or newer; **1.88** or newer with the `heapless09` feature. Builds for any
target, including bare metal.

### Dependencies

None, only `core`. `heapless` and the `alloc` crate are optional, see
[Feature flags](#feature-flags).

### Packaging

The crate is `sofa-buffers-corelib-no-std`, the namespace `sofab`:

```bash
cargo add sofa-buffers-corelib-no-std
```

### Feature flags

Switch off wire types you do not need to save flash:

| Feature | Default | Enables |
|---------|:------:|---------|
| `fixlen` | on | `fp32`, `fp64`, `string`, `blob` |
| `array` | on | arrays |
| `sequence` | on | nested messages |
| `fp64` | on | 64-bit floats (includes `fixlen`) |
| `value64` | on | 64-bit integers; off means 32-bit |
| `heapless` | off | support for `Vec` of `heapless` 0.8 as the destination of an array |
| `heapless09` | off | the same for `heapless` 0.9 |
| `alloc` | off | the same for `alloc::vec::Vec`; needs an allocator |

```toml
# Smallest build: integers only, 32-bit values. The crate is still `sofab`.
sofa-buffers-corelib-no-std = { version = "0.13", default-features = false }
```

What a reduced build cannot read is listed under
[Footprint profile](#footprint-profile-what-a-reduced-build-cannot-consume). RustSec lists
soundness advisories for `heapless` 0.8 that are only fixed in 0.9, so prefer `heapless09`.
`sofabgen` enables the container feature that its generated code needs.

Check at compile time that the features you rely on are enabled:

```rust
// Compile error unless this `sofab` was built with fp64 + array support and 64-bit values.
sofab::require!(fp64, array, value64);
```

Accepted names: `fixlen`, `array`, `sequence`, `fp64`, `value32`, `value64`. The same
information is in the constants of `sofab::config`.

## Why this design

| Goal | How |
|------|-----|
| Streaming **out** | `OStream` writes into a small caller buffer and calls a `Flush` sink when it fills. |
| Streaming **in** | `IStream` takes chunks of any size; a message may split at any byte. |
| No unnecessary copies | Payloads are passed on as a slice of the input. |
| No allocation | All state is in caller buffers and two small structs. |
| Small footprint | Cargo features remove whole code paths; 0.6 to 2.5 KB of flash. |
| Type safety | `#![forbid(unsafe_code)]`; element widths are type parameters. |
| Reserve-offset | `OStream::with_offset` leaves room at the front for a protocol header. |
| Cross-language compatibility | The shared conformance vectors run in the test suite. |

## Usage

### Serialize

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

Strings are written with `write_str`, which takes a `&str`. `write_fixlen` is for floats and
blobs and refuses the string type with `Error::Argument`.

### Serialize stream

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

A sink may also *take* the buffer, for example for DMA. It then installs the next one through
a `Handover`, and can recycle the old one:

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

### Deserialize

Implement `Visitor` for the field kinds you need; other fields are skipped.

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

Strings arrive as raw bytes. Generated code checks them with `core::str::from_utf8` and
reports `Error::InvalidMsg` if they are not valid UTF-8; do the same in your own visitor.

### Deserialize stream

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

| Result of `feed` | Meaning |
|---|---|
| `Ok(Status::Complete)` | the bytes end at a field boundary |
| `Ok(Status::Incomplete)` | the bytes end inside a field or an open sequence; feed more, or treat it as truncation at the end of input |
| `Err(Error::InvalidMsg)` | malformed message, or one that this build cannot read |

There is no extra step at the end. After an error, every further `feed` returns it again;
start the next message with `IStream::new()`. Fields before the error have already reached
your visitor.

### Sequence framing, and the hold-back window

Open a nested message with `write_sequence_begin_lazy(id)`. The closer depends on the
position in the schema, not on the value:

| Position | Closer | A sequence without content |
|---|---|---|
| `struct` / `union` field, array field | `write_sequence_end` | is not written |
| `struct`, `union` or array **inside** an array | `write_sequence_end_keep` | is written as an empty frame |

```rust
let mut buf = [0u8; 32];
let mut os = sofab::OStream::new(&mut buf);
os.write_sequence_begin_lazy(1).unwrap();   // a struct field that stays all-default
os.write_sequence_end().unwrap();
assert_eq!(os.bytes_used(), 0);             // omitted entirely: zero bytes
```

Up to 8 nested sequences without content are left out (`LAZY_SEQ_DEPTH`, not configurable). A
deeper one is written as an empty frame: two more bytes, the same value for every reader.

If a write returns `Error::BufferFull`, install a larger buffer with `buffer_set` and repeat
it. This is only safe if the buffer did not end in the middle of a field.

### Code generator

`sofabgen --lang rust` with `corelib: rs-no-std` emits one type per message. A hand-written
stand-in:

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

Helpers that generated code uses, and that you can use too:

| Symbol | Purpose |
|---|---|
| `seq::place_elem` | put a `string` or `blob` element at the index given by its id |
| `seq::reserve_elem`, `seq::reserve_row` | create the slot of a struct, union or nested element, or a matrix row |
| `seq::check_index`, `seq::check_len` | the checks alone |
| `seq::SeqVec` | trait of the supported containers; implement it for your own |
| `floats::bits_equal_f32`, `bits_equal_f64` | compare two float arrays bit by bit: `-0.0` differs from `0.0`, and a NaN equals only the same NaN |
| `PayloadAcc<N>` | join a payload that arrives in pieces, up to `N` bytes |

The library has no built-in limits. Each `seq` call takes one: `Bound::Schema(n)` for the
schema's `count` or `maxlen`, which fails with `InvalidMsg`, or `Bound::Cap(n)` for the
configured limit of a field without one, which fails with `LimitExceeded`. A full `heapless`
container fails with `Argument`.

## Memory handling

| Buffer | Owner | Must stay valid |
|---|---|---|
| Output buffer | caller | as long as the `OStream` uses it |
| Bytes handed to a `Flush` sink | caller | until the sink returns; copy them, or take the buffer through a `Handover` |
| Input chunk | caller | during the `feed` call |
| `string` / `blob` piece in a callback | caller (a slice of the input) | until the callback returns; copy what you keep |

- **Output buffer.** The library never allocates or grows it. Without a sink, a full buffer
  returns `Error::BufferFull`. A sink only ever receives memory inside the installed buffer.
- **`buffer_set`** installs the next buffer. With a sink, the bytes written so far are flushed
  first; without one they stay in the old buffer, which is yours.
- **`MIN_OUTPUT_BUFFER` is `1`.** It applies to `buffer.len() - offset` of a buffer installed
  with a sink; a smaller one is refused with `Error::Argument`. Without a sink there is no
  minimum.
- **No wire value decides an allocation.** The crate allocates nothing, and there is no
  library-owned buffer for a field cut by a chunk boundary. Decoded values land in the fields
  of your `Visitor`.
- **NaN** is always written as `0x7FC00000` (`fp32`) or `0x7FF8000000000000` (`fp64`). Its
  sign and payload are lost.

## Build & test

```bash
cargo build --all-features
cargo test --all-features                                            # all tests
cargo test --test vectors_tests --all-features -- --nocapture        # shared vectors; prints how many ran
rustup target add thumbv7em-none-eabihf
cargo build --lib --all-features --target thumbv7em-none-eabihf      # bare metal
```

All combinations of wire features, with [`cargo-hack`](https://github.com/taiki-e/cargo-hack):

```bash
cargo hack --feature-powerset --no-dev-deps --exclude-features alloc,heapless,heapless09 clippy --lib -- -D warnings
cargo hack --feature-powerset --exclude-features alloc,heapless,heapless09 test \
  --test config_tests --test vectors_tests --test id_max_tests --test nan_tests
```

The block of the shared vectors about growing arrays is not run: this library never grows one.
CI also runs the tests on a big-endian machine (s390x, emulated).

### Footprint profile: what a reduced build cannot consume

| Build option | Limit of this build | What it cannot read |
|---|---|---|
| `value64` off | 32-bit integers; field ids up to 2²⁹−1 (`sofab::ID_MAX`) | larger values and ids: `Error::InvalidMsg`. Writing one returns `Error::Argument`. The value types change, so 32-bit and 64-bit builds are not ABI-compatible. |
| `fixlen`, `array`, `sequence` or `fp64` off | without these wire types | every message that contains one, **even in a field your schema does not know**: `Error::InvalidMsg` |
| `LAZY_SEQ_DEPTH` = 8, always | 8 empty nested sequences are left out | nothing; deeper ones only cost two bytes each |

Use a reduced build only if you control both ends of the connection. A 32-bit build cannot
read the shared vectors with 64-bit values. CI tests the full build and each reduced one.

## Benchmarks

```bash
cargo bench --bench perf       # CPU cycles and time per operation
cargo bench --bench bench      # throughput in MB/s
bash benches/run_callgrind.sh  # instructions per operation (needs valgrind)
```

Workloads and output format are the same for every SofaBuffers library ([BENCH_SPEC](https://github.com/sofa-buffers/documentation/blob/main/BENCH_SPEC.md)). The
instruction counts do not depend on the machine's speed; the other two do.
The `blob 1MB` rows mostly measure memory bandwidth. Compare them with each other only.

Results for all languages are in the [arena](https://github.com/sofa-buffers/arena).

### Footprint

```bash
tools/footprint.sh                             # Cortex-M0  (thumbv6m-none-eabi, default)
tools/footprint.sh thumbv7em-none-eabihf       # Cortex-M4F
tools/footprint.sh riscv32imc-unknown-none-elf # RISC-V 32 (RV32IMC)
```

**Flash** in bytes, measured with Rust 1.101. There is no static RAM (`.data`, `.bss`).

| Configuration | Cortex-M0 | Cortex-M4F | RISC-V 32 |
|---------------|----------:|-----------:|----------:|
| **MIN** — integers only, 32-bit (`default-features = false`) | **608 B** | **646 B** | **790 B** |
| integers only, 64-bit (`value64`) | 708 B | 766 B | 890 B |
| `+ sequence` (64-bit) | 1 024 B | 1 054 B | 1 304 B |
| `+ array` (64-bit) | 948 B | 1 018 B | 1 160 B |
| `+ fixlen` (fp32 / str / blob, 64-bit) | 1 057 B | 1 107 B | 1 305 B |
| all wire types, 32-bit | 1 879 B | 1 819 B | 2 297 B |
| **MAX** — all wire types, 64-bit (default) | **1 999 B** | **1 981 B** | **2 489 B** |
| generated-shape visitor (MAX) | 3 911 B | 3 849 B | 4 821 B |

The last row uses a visitor shaped like generated code, the others a minimal one.

**RAM** per stream on these targets:

| Configuration | `IStream` | `OStream` | total |
|---------------|----------:|----------:|------:|
| **MIN** — integers only, 32-bit | 12 B | 12 B | **24 B** |
| integers only, 64-bit | 24 B | 12 B | 36 B |
| `+ sequence` (64-bit) | 24 B | 48 B | 72 B |
| `+ array` (64-bit) | 24 B | 12 B | 36 B |
| `+ fixlen` (64-bit) | 32 B | 12 B | 44 B |
| all wire types, 32-bit | 32 B | 48 B | 80 B |
| **MAX** — all wire types, 64-bit (default) | 32 B | 48 B | **80 B** |

### Choosing between the two Rust corelibs

Both have the same wire format and nearly the same API.

| | `corelib-rs-no-std` (this crate) | [`corelib-rs`](https://github.com/sofa-buffers/corelib-rs) |
|---|---|---|
| Use it for | microcontrollers and firmware | servers and desktops |
| Needs | `core` only, no allocator | `std` |
| Built for | size (`opt-level = "z"`) | speed (`opt-level = 3`) |
| Wire format | parts can be switched off | always complete |
