# vanish-office

The text of Word (.docx), Excel (.xlsx) and PowerPoint (.pptx) files as Markdown, so that an agent can read an
attachment it cannot open. The server writes it beside the attachment when a message is sent, and the prompt names both.

- `text(document, format)`: headings, lists, tables, links, what pictures show by their author's words; Word with all
  changes accepted, then footnotes, endnotes and comments; Excel with the letters and numbers of the cells, dates, hours
  and percent as such; PowerPoint in the order of the slides, with the speaker's notes. Hidden sheets, rows, columns and
  slides are marked "(hidden)".
- `write_text(document, format, target)`: the same into a file, which exists only once it is complete.

Limits: a file of 16 MB, 64 MB unpacked (a part that is read twice counts twice), 256 open elements, 15 seconds: past
these there is no text. 1 MB of text; of a sheet 10,000 rows, 512 columns, 200,000 cells: past these the text says at its
end that it is cut. Documents are read one at a time.

Not read: pictures, charts, headers and footers, the numbers of numbered lists, files with a password, and the old
formats (.doc, .xls, .ppt).
