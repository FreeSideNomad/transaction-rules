# Replay the API scenarios

From a disposable checkout of `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`, copy [the public-API-only example](../consumer/review_api_consumer.rs) into `examples/`. The shipped mortgage JSON must remain under `examples/products/`.

```sh
CARGO_BUILD_JOBS=2 cargo run --locked --example review_api_consumer
```

Environment is Rust 1.100.1 on macOS arm64. The script prints eight numbered scenarios and three additional boundary observations. Assertions use fixed dates, payment amounts and account positions. All assertions passed, exit 0. [Raw output](consumer.log)

The example uses the same public surface as an independent application. The probe reused the pinned manifest's dev dependencies and dependency lock by running as a Cargo example. A first compilation needed a named local forecast after `reopen` so deref coercion could occur from a successful value. The exported example incorporates that correction.
