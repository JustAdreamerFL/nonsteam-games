# Translations

Standard gettext layout.

- `nonsteam-games.pot` is the template generated from Rust `tr()` calls and
  artwork style labels.
- `sk.po` is the Slovak catalogue. Poedit, Gtranslator or Lokalize can edit it.
- `msgfmt` compiles `sk.po` into `share/locale/sk/LC_MESSAGES/nonsteam-games.mo`
  during `cargo build`.

## When a UI string changes

```bash
./build.sh po     # extract, msgmerge into sk.po, compile-check
./build.sh i18n   # verify missing translations and placeholders
./build.sh dev
```

`./build.sh test` runs the i18n check and `msgfmt --check` before cargo tests.

## Adding a new language

```bash
msginit --no-translator --locale=de --input=po/nonsteam-games.pot --output-file=po/de.po
```

Then add the language to `LINGUAS`, translate the `.po`, and include it in the
packaging copy step. The app resolves the locale directory from its install
root (`share/locale`), so no source changes are needed for extra `.mo` files.

## Conventions

- English text is the `msgid`; never hand-edit generated `.pot` files.
- Keep `{name}` placeholders identical in `msgid` and `msgstr`.
- Use `// Translators:` above a `tr()` call for translator comments.
- `./build.sh po` un-obsolesces artwork style labels that are translated
  dynamically through `tr(style_label())`.
