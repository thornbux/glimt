# The translations

What a change that adds or changes a UI text does in `po/`. AGENTS.md, *Language*, holds the
rule itself: every new text in all fourteen languages, in the same commit.

The interface ships in fifteen languages: English and the translations in `po/*.po` (Czech,
Danish, German, Spanish, Finnish, French, Icelandic, Italian, Dutch, Norwegian bokmål and
nynorsk, Polish, Brazilian Portuguese and Swedish), listed in `lang::LANGUAGES`. **Every new UI
text, `tr("…")` or `tf!("…")`, is translated into each of the fourteen `po/*.po` files in the
same commit**, `po/no_nb.po`
first, then the others.

- `lang::tests::every_language_has_every_text` fails while a language lacks a text of
  `no_nb.po`, and `translations_keep_placeholders` while a translation drops a `{name}`. A
  `tf!` whose text has a `{name}` it is not given, or that is given a name its text lacks,
  does not compile.
- Keep the key names as the menus show them (Ctrl, Shift, Enter, Esc, Delete), and the
  `%field%` template names unchanged.
- Use only the double quotation marks (`«»`, `“”`, `„`, `”`), one style of quotes in every
  language. The single ones (`‘`, `‚`, `‹`, `›`) are left out by choice, as Inter has them;
  the corner brackets (`「」`) also because Inter lacks them.
- A noun counted with `count` has the forms that its language's `plural_form` picks from: two
  in most languages, three in Polish and Czech (one, few, many).

`po/glimt.pot` is the template for a new language: no_nb.po with every translation empty,
written by `python3 tools/pot.py` (AGENTS.md, *Before every commit*).
`lang::tests::the_template_has_every_text` fails while it lacks a text of no_nb.po. A new
language is added with its `.po` file, a line in `lang::LANGUAGES` and, unless its plural
rule is "one and many", its rule in `plural_form` and in the table of
`plural_form_follows_each_po_header`, which fails while a `.po`'s Plural-Forms header is not
there or `plural_form` picks other forms than it says.

The translations are written by the agent that adds the text, in all fourteen languages. Only
Norwegian bokmål (`po/no_nb.po`) is read by a native reader, the maintainer. So a new or
changed text is written in all fourteen languages as before, but its entry is marked
`#, fuzzy` (on the line before its `msgid`) in every language except `no_nb.po`, until a native
reader has read it. Glimt shows a fuzzy translation like any other (`lang::parse`), and
`lang::tests::only_norwegian_bokmal_is_read_by_a_native_reader` fails on an entry of another
language without the mark, and on one of `no_nb.po` with it. The tests check only that each text
is there and keeps its placeholders, not that it reads well. The maintainer decides who reads
which other language, and `READ_BY_A_NATIVE_SPEAKER` in lang.rs then gets it. An agent changes another text's translation only when it is wrong, and
says so in the commit message.
