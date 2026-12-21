# Architecture flow and responsibility map

```mermaid
flowchart LR
    P["AccountType data"] --> R["RuntimeBuilder"]
    E["Calendars and expression extensions"] --> R
    R --> C["Compiled formulas and product Plan"]
    O["OpenParams or restored state"] --> B["AccountCore and bound calendars"]
    C --> B
    B --> P2["Account Plan with effective-dated rules"]
    P2 --> F["Forecast: restart or resume"]
    P2 --> L["Live: open day and pending postings"]
    L -->|"Projection"| F
    F --> S["Solve against forecast state"]
    S -->|"Revised slots after success"| L
    S -->|"Revised slots after success"| F
    L -->|"Take postings"| H["Host ledger/history"]
    H -->|"Supply history for replay"| L
    L -->|"Save compact state"| D["Host storage"]
    D -->|"Load rebuilt plan"| B
```

| Responsibility | Primary source at v0.4.0 | Boundary |
|---|---|---|
| Serializable product, authoring names and transaction types | `src/model.rs:171–246,386–423,631–770` | Runtime construction validates the authoring representation |
| Calendar registration and position/date conversion | `src/calendars.rs`, `src/dates.rs`, `src/account.rs:489–564` | business-calendar supplies date rules. Engine binds them to a product and account |
| Built-ins and extension registration | `src/namespaces.rs:48–69,104–205`, `src/runtime.rs:301–405` | safe-expr compiles and evaluates; account runtime provides financial context and helper functions |
| Product program compilation and account-rule cache | `src/expressions.rs:27–117` | Exact source deduplication, reusable programs and separate account-rule environment |
| Compiled positional references, effective activity and schedule/tier selection | `src/plan.rs:132–252,314–377,502–704,832–889` | Base plan shared when possible; account-specific plan derives from terms |
| Common state, fresh/resumed forecast, live day and extension frame | `src/account.rs:145–252,430–486,814–889,1021–1129` | Distinct public account modes over one shared data model |
| Account-rule validation and atomic change orchestration | `src/rules.rs:224–385,714–760`, `src/runtime.rs:768–879` | Build revised terms on scratch state, then derive/replay/re-solve as required |
| Forecast batch phases and shared arithmetic | `src/forecast.rs:25–183` | Reset and simulate to a start-of-day cutoff |
| Live and historical execution, roll and adjustment | `src/live.rs:83–109,139–292,361–441,591–737,745–862`, `src/diff.rs:32–78` | Keep day state, produce ordered postings and consume caller-supplied history |
| Payment window, trial forecasts and closing balance | `src/account.rs:814–889`, `src/solver.rs:40–315`, `src/runtime.rs:100–117` | Keep one solver and share calculations with projection |
| Save/load and version identity | `src/state.rs:18–63,288–482`, `src/runtime.rs:649–686,690–735` | Account state is distinct from product and host ledger history |
| Exported API | `src/lib.rs:121–164`, `src/error.rs:24–65` | Re-exports include calendar and expression types. Changes in those dependencies can affect direct callers |
