# vanish-office

The text of Word (.docx), Excel (.xlsx) and PowerPoint (.pptx) files as Markdown, so that an agent can read an
attachment it cannot open. The server writes it beside the attachment when a message is sent, and the prompt names both.

- `text(document, format)`: headings, lists, tables, links, what pictures show by their author's words; Word with all
  changes accepted, then footnotes, endnotes and comments; Excel with the letters and numbers of the cells, dates, hours
  and percent as such; PowerPoint in the order of the slides, with the speaker's notes. Hidden sheets, rows, columns and
  slides are marked "(hidden)".
- `write_text(document, format, target)`: the same into a file, which exists only once it is complete.

The limits are the `MAX_` constants in `src`. Past the size of the file, its size unpacked (a part that is read twice
counts twice), the depth of its elements or the time there is no text. Past the length of the text, or the rows, columns
or cells of a sheet, the text says at its end that it is cut. Documents are read one at a time.

Not read: pictures, charts, headers and footers, the numbers of numbered lists, files with a password, and the old
formats (.doc, .xls, .ppt).
