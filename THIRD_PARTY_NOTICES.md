# Third-party notices

## Native Shell (NSH)

- Source: https://github.com/longbridge/nsh
- Revision: f9a92de9e5467e99d3b7655c15e8966232b709c7 (0.8.0)
- License: Apache License 2.0, included in `licenses/NSH-APACHE-2.0.txt`.
- Used as the Rust UI engine and native Windows backend. NSH is not modified.

## FluentCleaner

- Source: https://github.com/builtbybel/FluentCleaner
- Copyright: (c) 2026 A Belim app creation
- License: MIT, included in `licenses/FluentCleaner-MIT.txt`.
- Referenced for Winapp2 format semantics and transparent cleaning behavior.
  Roomy's rule parser and cleaning engine are independently implemented in Rust.

## Winapp2 rule data

- Source: https://github.com/MoscaDotTo/Winapp2
- License: https://github.com/MoscaDotTo/Winapp2/blob/master/License.md (CC-BY-SA-4.0)
- The complete community database is **not redistributed** by Roomy.
- A user importing or redistributing Winapp2 data must retain the upstream attribution,
  license, and share-alike requirements. Importing rules does not make them safe.
- Any example or built-in rules provided by Roomy are independently authored,
  not copied from Winapp2. No affiliation or endorsement is implied.

NSH's transitive Rust dependencies retain their own licenses; the dependency lockfile
records the exact versions resolved by GitHub Actions.
