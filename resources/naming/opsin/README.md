# Retained OPSIN data

`elementaryAtoms.xml` supplies element names for ReShiki's command palette.
The [catalog XML and phane fixtures](../../../tests/fixtures/naming/opsin/README.md)
support ReShiki's naming integration tests. These selected files are unchanged
data copies from the nazuchem revision pinned in `Cargo.toml`. No naming engine
source or generated parser tables are retained here.

The original source is [OPSIN `3.0-SNAPSHOT`, commit
`42e87ac6efb1bd9f578986f5ea7ee1faa8e93c91`](https://github.com/dan2097/opsin/tree/42e87ac6efb1bd9f578986f5ea7ee1faa8e93c91),
copyright 2017 Daniel Lowe, under the MIT license. [LICENSE](LICENSE) is the
unchanged upstream license. XML files originate in
`opsin-core/src/main/resources/uk/ac/cam/ch/wwmm/opsin/`; `phanes.txt` originates
in `opsin-inchi/src/test/resources/uk/ac/cam/ch/wwmm/opsin/`.

[provenance.json](provenance.json) records every retained file's location,
purpose, original nazuchem path, byte length and SHA256. When updating nazuchem,
compare each copy with the file at its recorded source path in the new revision.
Refresh the [catalog manifest](../../../src/naming/catalog/provenance.json)
with the new XML hashes and the parser's `RESOURCE_FINGERPRINT`. The fingerprint
covers all parser resources, including files outside this repository.
The `opsin_provenance_pins_every_retained_file` test checks the byte length and
SHA256 of every manifest entry, including the runtime XML, catalog XML fixtures,
phane fixtures and license text.
