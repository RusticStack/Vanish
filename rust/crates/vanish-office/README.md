# vanish-office

The text of Word (.docx), Excel (.xlsx) and PowerPoint (.pptx) files as Markdown, so that an agent can read an
attachment it cannot open. The server writes it beside the attachment when a message is sent, and the prompt names both.

- `text(document, format)`: headings, lists, tables, links; Word with all changes accepted, then footnotes, endnotes
  and comments; Excel with the letters and numbers of the cells, dates as dates, hidden sheets marked; PowerPoint in
  the order of the slides, with the speaker's notes.
- `write_text(document, format, target)`: the same into a file, which exists only once it is complete.

Limits: a file of 16 MB, 64 MB unpacked, 1 MB of text; of a sheet 10,000 rows, 512 columns, 200,000 cells. What is
cut is said at the end of the text.

Not read: pictures, charts, headers and footers, the numbers of numbered lists, files with a password, and the old
formats (.doc, .xls, .ppt).
