; XML as OpenIDEA colours it (CodeMirror's lang-xml under the Islands schemes),
; which is IntelliJ's XML scheme: `<`, `>`, `</`, `/>` and the name in the tag
; colour, attribute names in their own (plain in the dark schemes), values,
; quotes included, as strings, and element text uncoloured.

; `<?xml …?>` and other processing instructions: one keyword-coloured run.
[
  (XMLDecl)
  (PI)
  (StyleSheetPI)
  (XmlModelPI)
] @keyword

(Comment) @comment

(STag ["<" ">"] @tag)
(ETag ["</" ">"] @tag)
(EmptyElemTag ["<" "/>"] @tag)

(STag (Name) @tag)
(ETag (Name) @tag)
(EmptyElemTag (Name) @tag)

(Attribute (Name) @markup.attribute)
(Attribute (AttValue) @string)

[
  (EntityRef)
  (CharRef)
  (CDSect)
] @string
