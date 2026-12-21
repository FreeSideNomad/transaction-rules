# Cargo package inventory

I ran `cargo package --list --locked --offline` in an unmodified archive of the pinned commit. The list includes the two tracked quality reports under `reports/`. [Pinned package list](logs/package-list-pinned.log)

I also ran `cargo package --list --allow-dirty --locked --offline` in the working tree while preparing this review. That inventory includes untracked handover, design and review material, including files under `review-0.4.0/`. The command lists prospective package contents without uploading a crate. This result concerns releases built from a dirty checkout or a later commit that tracks the review artifacts. [Working tree package list at the time of the check](logs/package-list-working-tree.log)

Use a clean release checkout and verify the package inventory. If the project commits internal review material, explicitly exclude it from the crate or use an include list.
