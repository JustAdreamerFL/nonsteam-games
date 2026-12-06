# UI strings

English is the source language and lives in the Rust/Blueprint UI as the key.
Translations are JSON maps from that English key to the localized text.

- `sk.json` is the Slovak catalogue.
- Placeholders such as `{name}` must be identical in the key and the value.
- `./build.sh i18n` verifies that every literal `tr("...")` key has a
  translation and that placeholders match. `./build.sh test` runs it first.
- Dynamic strings such as artwork style labels are translated through
  `tr(&style_label(...))`; the checker reports them as unused notes, not errors.

To add or change a string:

1. Add or edit the English `tr("...")` call in the Rust code, or the literal in
   a `.blp` file.
2. Add the same English key with the Slovak value to `sk.json`.
3. Run `./build.sh i18n` and then `./build.sh dev`.

If you change a `.blp` literal, also run `./build.sh ui` so the checked-in
`*.ui` files are regenerated.
