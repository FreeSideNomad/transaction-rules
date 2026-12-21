# Replay

Use the pinned source at `31fad1824c6033aa7c62bbf10bf4cf89acdb03b7`. Run the integration test target from the repository root.

```sh
cargo test --locked --test financial_products
```

The [log](product-suite.log) shows 27 passes. Review [the matrix](../products.csv) against the source references to see which scenarios the assertions cover. The guide examples are Rust documentation examples included via `src/lib.rs:118`. This lane ran the annotated integration suite. The coordinator's shared doctest check independently covers those snippets. No third-party product policies were audited.
