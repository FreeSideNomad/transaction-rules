# Replay performance evidence

Run on the pinned release 31fad1824c6033aa7c62bbf10bf4cf89acdb03b7. Warm all three examples with a release build before measurement and avoid concurrent Rust builds. The baseline recorded machine and toolchain. before.log and after.log show the remaining ambient load.

```sh
cargo build --locked --release --example bench_mortgage --example bench_schedule --example bench_live
cargo run --locked --release --example bench_mortgage -- 20
cargo run --locked --release --example bench_schedule
cargo run --locked --release --example bench_live
```

Run the last three commands in order five times and capture outputs as mortgage-1.log, schedule-1.log, live-1.log and then increment the run number. Each recorded invocation exited 0. Expected mortgage payment and simulator pass count are 2761.69 and 15. Timing varies by machine and load. Run python3 aggregate.py from this evidence directory to regenerate the 160 sample rows and 32 summary rows.
