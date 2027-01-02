# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.400] - 2027-01-02

### Fixed

- Streamed Markdown holds an HTML fence opener across three paragraphs before nested fence pairs (#4347)

## [0.1.399] - 2027-01-02

### Fixed

- Streamed Markdown allows a quoted footnote metadata delimiter to reopen after the quote ends (#4346)

## [0.1.398] - 2027-01-02

### Fixed

- Streamed Markdown keeps a list open across a lazily continued quoted footnote HTML block (#4340)
- Streamed Markdown keeps a definition item open across a lazily continued quoted footnote HTML block (#4342)

## [0.1.397] - 2027-01-02

### Fixed

- Streamed Markdown keeps an unclosed fence across a footnote blank line, matching one-shot rendering (#4338)

## [0.1.396] - 2027-01-02

### Fixed

- Streamed Markdown recognizes an inline container footnote chain in lazy continuation, matching one-shot rendering (#4332)
- Streamed Markdown limits pending quoted metadata suppression to an open blockquote, matching one-shot rendering (#4335)

### Changed

- Docs: avoid duplicate user PATH entries when repeating the Windows install steps (#4334)

## [0.1.395] - 2027-01-02

### Fixed

- Streamed Markdown treats a quoted lazy-footnote HTML tag as inline after a hidden reference definition, matching one-shot rendering (#4330)

## [0.1.394] - 2027-01-02

### Fixed

- Streamed Markdown scopes a lazy quoted footnote HTML block to its closed container, matching one-shot rendering (#4328)

### Changed

- Docs: add AI API (aiapi.network) to the OpenAI-compatible providers guide (#4327)

## [0.1.393] - 2027-01-01

### Fixed

- Streamed Markdown keeps a lazy quoted footnote paragraph open across inline HTML, matching one-shot rendering (#4324)

## [0.1.392] - 2027-01-01

### Fixed

- Streamed Markdown keeps a footnote metadata closer from reopening a metadata block, matching one-shot rendering (#4320)
- Streamed Markdown keeps a definition item across a lazy quoted footnote fence, matching one-shot rendering (#4321)
- Streamed Markdown recognizes footnote indented code in list item content, matching one-shot rendering (#4322)

## [0.1.391] - 2027-01-01

### Fixed

- Streamed Markdown ends a definition list before a dedented paragraph following a lazy quoted footnote fence, matching one-shot rendering (#4318)

### Changed

- Update LICENSE copyright year to 2026-2027 (#4317)

## [0.1.390] - 2027-01-01

### Fixed

- Streamed Markdown recognizes a quoted table header lazily continued after a hidden reference definition, matching one-shot rendering (#4314)
- Streamed Markdown closes a lazy quoted footnote container before a following fence, matching one-shot rendering (#4315)

## [0.1.389] - 2027-01-01

### Fixed

- Streamed Markdown starts a fresh quote after a hidden reference definition instead of lazily continuing the previous paragraph, matching one-shot rendering (#4312)

## [0.1.388] - 2027-01-01

### Fixed

- Streamed Markdown keeps a quoted setext line after a hidden reference definition as a paragraph, matching one-shot rendering (#4309)
- Streamed Markdown keeps pending quoted metadata content out of lazy paragraphs, matching one-shot rendering (#4310)

## [0.1.387] - 2027-01-01

### Fixed

- Streamed Markdown keeps the indented loose definition list title continuation loose, matching one-shot rendering (#4305)
- Streamed Markdown keeps the quoted reference-definition paragraph open for indented continuation, matching one-shot rendering (#4306)
- Streamed Markdown ends a nested footnote definition before a dedented fence, matching one-shot rendering (#4308)

## [0.1.386] - 2027-01-01

### Fixed

- Streamed Markdown keeps the list open across a lazy quoted footnote thematic break, matching one-shot rendering (#4301)

## [0.1.385] - 2027-01-01

### Fixed

- Streamed Markdown unwraps quoted list items in a lazy footnote chain, matching one-shot rendering (#4300)

## [0.1.384] - 2027-01-01

### Fixed

- Streamed Markdown keeps the fence open for a stale container-fence closer without a rewrite, matching one-shot rendering (#4297)

## [0.1.383] - 2027-01-01

### Fixed

- Streamed Markdown keeps the fence open after a nested-list footnote definition, matching one-shot rendering (#4293)

## [0.1.382] - 2026-12-31

### Fixed

- Streamed Markdown keeps the list container across a lazy quoted footnote fence, matching one-shot rendering (#4289)

## [0.1.381] - 2026-12-31

### Fixed

- Streamed Markdown keeps a list open across a lazy quoted footnote chain, matching one-shot rendering (#4286)

## [0.1.380] - 2026-12-31

### Fixed

- `/export` in the REPL keeps the requested file extension instead of appending `.txt` to any name not already ending in it (#4283)
- Streamed Markdown keeps an indented continuation after a quoted footnote reference definition, matching one-shot rendering (#4284)

## [0.1.379] - 2026-12-31

### Fixed

- Streamed Markdown closes a dedented list fence when the scan pairs a closer with an untracked opener, matching one-shot rendering (#4280)

## [0.1.378] - 2026-12-31

### Fixed

- Streamed Markdown resets quoted table state on a container block, matching one-shot rendering (#4277)

## [0.1.377] - 2026-12-31

### Fixed

- Streamed Markdown holds explicit forward references across intervening paragraphs, matching one-shot rendering (#4273)

## [0.1.376] - 2026-12-31

### Fixed

- Streamed Markdown keeps a footnote metadata block across a streamed blank line, matching one-shot rendering (#4272)

## [0.1.375] - 2026-12-31

### Fixed

- Streamed Markdown keeps an open list across a nested quoted lazy continuation, matching one-shot rendering (#4269)

## [0.1.374] - 2026-12-31

### Fixed

- Streamed Markdown keeps a quoted list open across a lazy footnote chain, matching one-shot rendering (#4265)

## [0.1.373] - 2026-12-31

### Fixed

- Streamed Markdown recognizes a container-relative footnote definition opener, matching one-shot rendering (#4261)
- Streamed Markdown keeps a lazy quoted footnote chain inside the definition container, matching one-shot rendering (#4260)

## [0.1.372] - 2026-12-31

### Fixed

- Streamed Markdown opens a quoted metadata block after a hidden reference definition, matching one-shot rendering (#4256)

## [0.1.371] - 2026-12-31

### Fixed

- Streamed Markdown closes a boundary fence even when the normalization scan treats the closer as an opener, matching one-shot rendering (#4254)
- Streamed Markdown closes a streamed fence despite a stale normalization frame, matching one-shot rendering (#4253)

## [0.1.370] - 2026-12-30

### Fixed

- Streamed Markdown holds a repeated forward reference until a later definition, matching one-shot rendering (#4249)

## [0.1.369] - 2026-12-30

### Fixed

- Streamed Markdown keeps a definition container across a lazy quoted footnote fence, matching one-shot rendering (#4248)
- Streamed Markdown stops a dedented quoted empty list marker from continuing an open paragraph, matching one-shot rendering (#4247)

## [0.1.368] - 2026-12-30

### Fixed

- Streamed Markdown rechecks indented code after a list closes inside a definition container, matching one-shot rendering (#4243)

## [0.1.367] - 2026-12-30

### Fixed

- Streamed Markdown skips a table delimiter row as a list item in the stream scan, matching one-shot rendering (#4240)

## [0.1.366] - 2026-12-30

### Added

- Documented gajae-way and @layofflabs links in README/PHILOSOPHY/SUPPORT docs (#4237)

### Fixed

- Streamed Markdown keeps a loose definition-list title continuation loose after a code block, matching one-shot rendering (#4234)
- Streamed Markdown recognizes reference definitions after empty definition markers, matching one-shot rendering (#4236)

## [0.1.365] - 2026-12-30

### Added

- Document how to route Nodecode Cyber v1 through Chat Completions with the `local/` model prefix (#4226)

### Fixed

- Streamed Markdown keeps a container metadata opener across an HTML block, matching one-shot rendering (#4227)
- Streamed Markdown keeps a fence open after a lazy empty ordered item, matching one-shot rendering (#4229)
- Streamed Markdown keeps an HTML-block fence-like opener hold across a list fence, matching one-shot rendering (#4230)
- Streamed Markdown starts a container's indented code at block start before metadata, matching one-shot rendering (#4231)
- Streamed Markdown strips the list container indent in streamed reference definitions, matching one-shot rendering (#4232)
- Streamed Markdown requires term context for definition markers in the fence scan, matching one-shot rendering (#4233)

## [0.1.364] - 2026-12-30

### Fixed

- Streamed Markdown opens the top-level fence after a lazily quoted footnote fence, matching one-shot rendering (#4224)

## [0.1.363] - 2026-12-30

### Fixed

- Streamed Markdown keeps a lazily quoted footnote paragraph open across a list boundary, matching one-shot rendering (#4222)

## [0.1.362] - 2026-12-29

### Fixed

- Streamed Markdown holds an indented HTML-nested fence opener across intervening paragraphs, matching one-shot rendering (#4216)
- Streamed Markdown keeps a quoted setext paragraph after a hidden definition chain, matching one-shot rendering (#4218)
- Streamed Markdown keeps a quoted footnote's indented code across blank lines, matching one-shot rendering (#4219)
- Streamed Markdown ends an empty list item before tracking the top-level fence, matching one-shot rendering (#4220)

## [0.1.361] - 2026-12-29

### Fixed

- Streamed Markdown keeps the ordered list after chained quoted footnote reference definitions consistent with one-shot rendering (#4212)
- Streamed Markdown keeps a quoted list's lazy setext paragraph open so a following definition list and ordered list match one-shot rendering (#4214)
- Streamed Markdown holds the trailing fence after a chained quoted empty footnote definition, keeping the following line inside the code block (#4215)

## [0.1.360] - 2026-12-29

### Fixed

- Streamed Markdown keeps the ordered-list continuation after a quoted footnote reference definition consistent with one-shot rendering (#4209)
- Streamed Markdown closes a stale nested quote depth after a shallower quoted reference definition, so a later indented `---` line stays inside the code block and matches one-shot rendering (#4211)

## [0.1.359] - 2026-12-29

### Fixed

- Streamed Markdown keeps loose definition list paragraph spacing for continuation definitions after a nested code block, matching one-shot rendering (#4206)
- Streamed Markdown recognizes a quoted metadata opener after a list item's paragraph, keeping the quoted line hidden and matching one-shot rendering (#4207)
- Streamed Markdown keeps a pending metadata block closed instead of reopening it after lazily continued list content, matching one-shot rendering (#4208)

## [0.1.358] - 2026-12-29

### Fixed

- Streamed Markdown keeps an indented code block after a quoted empty footnote definition and an unquoted HTML block line in one piece, matching one-shot rendering (#4203)

### Documentation

- Document CodingPass, Anubis Router and OakLM as OpenAI-compatible providers, including the `local/` prefix for unprefixed or vendor-prefixed ids and each provider's quota and error notes (#4198, #4199, #4200)
- Describe Flatkey's image, video and text models and note that Claw uses its text models (#4204)

## [0.1.357] - 2026-12-28

### Fixed

- Streamed Markdown tracks a list item's indented code block after collapsed marker padding so a following line at the item's content indent can start a metadata opener and match one-shot rendering (#4196)

## [0.1.356] - 2026-12-28

### Fixed

- Streamed Markdown keeps holding a closed metadata block's hidden reference definition run across continuation lines such as an indented title, so following content renders in the same chunk and matches one-shot rendering (#4194)

## [0.1.355] - 2026-12-28

### Fixed

- Streamed Markdown defers a blank-line boundary inside an open footnote definition before an indented continuation line, keeping the footnote's indented code block intact and matching one-shot rendering (#4192)

## [0.1.354] - 2026-12-28

### Fixed

- Streamed Markdown skips leading blank lines when detecting definition-list continuation after hidden reference definitions, so a definition item following a blank line and reference definition renders correctly (#4190)

## [0.1.353] - 2026-12-27

### Fixed

- Streamed Markdown strips tab-indented quote markers on continuation lines when re-emitting captured reference definitions, so quoted definitions with a tab continuation stay hidden across chunks and match one-shot rendering (#4188)

## [0.1.352] - 2026-12-27

### Fixed

- Streamed Markdown strips chained hidden reference definitions including duplicate labels, so a following `: item` continues the definition list and matches one-shot rendering (#4186)

## [0.1.351] - 2026-12-27

### Fixed

- Streamed Markdown applies normalized fence length rewrites to the stream boundary scanner's fence stack, so widened openers are not closed early by shorter raw fence lines and trailing block content stays in the same code block (#4184)

## [0.1.350] - 2026-12-27

### Fixed

- Streamed Markdown preserves a pending definition-list term across chained hidden reference definitions, including indented footnote-shaped definition lines, so a following `: item` still renders as a definition item and matches one-shot rendering (#4182)

## [0.1.349] - 2026-12-27

### Fixed

- Streamed Markdown treats a setext underline line at a shallower quote depth than an open quoted paragraph as lazy paragraph text, so a following ordered list keeps continuing numbering instead of splitting at a blank line and restarting (#4180)

## [0.1.348] - 2026-12-27

### Fixed

- Streamed Markdown keeps a quoted setext underline line (`> ===`) as paragraph text after a quoted hidden reference definition, so the scanner tracks the following blocks and indented code as one-shot rendering does (#4178)

## [0.1.347] - 2026-12-27

### Documentation

- Document HaryAI as an OpenAI-compatible provider, including the `local/` prefix for unprefixed ids and the prepaid `402 insufficient_user_quota` error (#4176)

## [0.1.346] - 2026-12-27

### Fixed

- Streamed Markdown treats a fence after chained unquoted empty footnote definitions following a quoted empty footnote (`> [^1]:` then `[^2]:`) as inside the quote, keeping a later fence open and matching one-shot rendering (#4174)

## [0.1.345] - 2026-12-27

### Fixed

- Streamed Markdown holds the chunk after a pending metadata block closes until a visible block arrives, keeping one-shot separator spacing after metadata blocks inside list or container content (#4172)

## [0.1.344] - 2026-12-27

### Fixed

- Streamed Markdown keeps a pending definition-list term across a hidden reference definition when a blank line follows, so a following `: def` item and its indented fence stay in the definition container and match one-shot rendering (#4170)

## [0.1.343] - 2026-12-27

### Documentation

- Document GMI Cloud as an OpenAI-compatible provider, including the `local/` prefix for vendor-prefixed ids and `plugins.maxOutputTokens` for its 16,384 output-token limit (#4168)

## [0.1.342] - 2026-12-27

### Fixed

- Streamed Markdown keeps a definition list open for a sibling definition item that dedents out of a nested container fence, matching one-shot rendering (#4165)

## [0.1.341] - 2026-12-27

### Documentation

- Fix the dead onomeo provider link in the local OpenAI-compatible provider documentation by pointing at the archived onomeo page (#4163)

## [0.1.340] - 2026-12-27

### Fixed

- Streamed Markdown keeps `at_block_start` after a reference definition that lazily continues a quoted empty footnote, so an ordered list item on the next unquoted line starts a new block and matches one-shot rendering (#4161)

## [0.1.339] - 2026-12-27

### Fixed

- Streamed Markdown recognizes a quoted footnote inline metadata opener after a quoted paragraph at the same quote depth, keeping the footnote metadata hidden and matching one-shot rendering (#4159)

## [0.1.338] - 2026-12-27

### Fixed

- Streamed Markdown treats a fence line whose normalization rewrite pairs it with an already-ended container fence as a fresh opener, keeping chunk splits aligned with one-shot rendering (#4157)

## [0.1.337] - 2026-12-27

### Fixed

- Streamed Markdown starts a new paragraph level when a blockquote line adds quote markers, so indented continuations in nested quotes keep their code block boundaries and match one-shot rendering (#4155)

### Documentation

- Add Voight OpenAI-compatible provider setup to the local provider documentation (#4154)

## [0.1.336] - 2026-12-27

### Fixed

- Streamed Markdown ends a container table when a following line dedents below the enclosing list or definition container, preventing an early chunk boundary in lazy paragraphs (#4152)

## [0.1.335] - 2026-12-27

### Fixed

- Streamed Markdown recognizes a reference-definition continuation after a metadata block (for example an indented `[^1]:` line after another reference definition), holding the chunk boundary and matching one-shot rendering (#4149)
- Update local OpenAI-compatible provider documentation for MartLLM keys using the `mart_` prefix while older `ull_` keys remain valid (#4150)

## [0.1.334] - 2026-12-27

### Fixed

- Streamed Markdown detects a quoted empty footnote indented inside a definition item, holding the chunk boundary so the following fence opens a top-level block and matches one-shot rendering (#4147)

## [0.1.333] - 2026-12-27

### Fixed

- Streamed Markdown tracks inline list items in chained footnote definitions, keeping subsequent `: more` definition items separate and matching one-shot rendering (#4145)

## [0.1.332] - 2026-12-27

### Fixed

- Streamed Markdown keeps a blockquote paragraph open across an empty ordered list marker line (lazy continuation) instead of starting a type-7 HTML block, matching one-shot rendering (#4143)

## [0.1.331] - 2026-12-27

### Fixed

- Streamed Markdown recognizes a quoted footnote definition with inline metadata content after a quoted reference definition as a block start, matching one-shot rendering (#4141)

## [0.1.330] - 2026-12-27

### Fixed

- Streamed Markdown keeps a dedented line that closes a normalized nested-fence opener in the same chunk, so widened openers stay paired with their closer and match one-shot rendering (#4139)

## [0.1.329] - 2026-12-27

### Fixed

- Streamed Markdown recognizes a metadata delimiter carried as quoted footnote definition inline content and holds boundaries until a closing delimiter arrives, matching one-shot rendering (#4137)

## [0.1.328] - 2026-12-27

### Fixed

- Streamed Markdown recognizes a metadata delimiter carried as footnote definition inline content and holds boundaries until a closing delimiter arrives, matching one-shot rendering (#4135)

## [0.1.327] - 2026-12-26

### Fixed

- Streamed Markdown treats a quoted footnote definition whose content is empty or indented code as leaving no paragraph open, matching one-shot rendering (#4133)

## [0.1.326] - 2026-12-26

### Fixed

- Streamed Markdown keeps deferred forward references across unfinished trailing blocks (paragraphs or list items not yet closed by a blank line), matching one-shot rendering (#4131)

## [0.1.325] - 2026-12-26

### Fixed

- Streamed Markdown counts completed paragraphs before releasing the nested-fence boundary hold, matching one-shot rendering (#4129)

## [0.1.324] - 2026-12-26

### Fixed

- Streamed Markdown keeps the open quoted paragraph depth across lazy blockquote continuation lines and recognizes a shallower quoted metadata delimiter as a block start, matching one-shot rendering (#4127)

## [0.1.323] - 2026-12-26

### Fixed

- Streamed Markdown closes stale open list containers before an inline footnote list item, matching one-shot rendering (#4125)

## [0.1.322] - 2026-12-26

### Fixed

- Streamed Markdown no longer treats a quoted paragraph continuation line as a table header, matching one-shot rendering (#4123)

## [0.1.321] - 2026-12-26

### Added

- Local OpenAI-compatible provider guide documents MartLLM and Ainestra Cloud hosted setups (#4118, #4120)

### Fixed

- Streamed Markdown keeps the nested-fence boundary hold across container fence-like lines after an HTML block, matching one-shot rendering (#4121)

## [0.1.320] - 2026-12-26

### Fixed

- Streamed Markdown keeps a forward reference deferred across a trailing unfinished paragraph after a completed fence block, matching one-shot rendering (#4116)

## [0.1.319] - 2026-12-26

### Fixed

- Streamed Markdown recognizes a quoted metadata opener carried by a quoted list item that interrupts an open quoted paragraph, matching one-shot rendering (#4114)

## [0.1.318] - 2026-12-26

### Fixed

- Streamed Markdown recognizes a quoted metadata opener after a quoted reference definition, matching one-shot rendering (#4112)

## [0.1.317] - 2026-12-26

### Added

- Local OpenAI-compatible provider guide documents DropRouter hosted setup (#4110)

## [0.1.316] - 2026-12-26

### Fixed

- Streamed Markdown treats a fence after a quoted empty footnote definition as a lazily quoted fence pulldown-cmark closes immediately, matching one-shot rendering (#4108)

## [0.1.315] - 2026-12-26

### Fixed

- Streamed Markdown tracks an indented code block started on a definition item line so a following dedented metadata delimiter is held as a metadata block, matching one-shot rendering (#4106)

## [0.1.314] - 2026-12-26

### Added

- API crate exposes an optional per-request JSON body transform hook for provider clients (#4103)

### Fixed

- Streamed Markdown recognizes a metadata delimiter that opens on a quoted list-item line, matching one-shot rendering (#4104)

## [0.1.313] - 2026-12-26

### Added

- Local OpenAI-compatible provider guide documents dory2-metal on Apple Silicon (#4099)

### Fixed

- Streamed Markdown recognizes a quoted metadata opener inside a list or definition container, matching one-shot rendering (#4100)

## [0.1.312] - 2026-12-26

### Fixed

- Streamed Markdown keeps the definition container state for an indented code block after an empty definition item, so a following metadata block matches one-shot rendering (#4097)

## [0.1.311] - 2026-12-26

### Fixed

- Streamed Markdown holds a forward reference across intervening footnote definitions instead of releasing it before the definition arrives, matching one-shot rendering (#4095)

## [0.1.310] - 2026-12-26

### Fixed

- Streamed Markdown does not split a widened code block after a scanned fence closer paired by normalization, matching one-shot rendering (#4093)

## [0.1.309] - 2026-12-26

### Fixed

- Streamed Markdown reopens a metadata block when a delimiter closes one and opens the next, matching one-shot rendering (#4091)

## [0.1.308] - 2026-12-26

### Fixed

- Streamed Markdown tracks fenced code blocks that start on a quoted list item line, preserving following indented code and matching one-shot rendering (#4089)

## [0.1.307] - 2026-12-26

### Fixed

- Streamed Markdown measures indented code after chained footnote openers, keeping following loose-list definitions intact and matching one-shot rendering (#4087)

## [0.1.306] - 2026-12-26

### Fixed

- Streamed Markdown recognizes a metadata block opener following an empty definition item, matching one-shot rendering (#4085)

## [0.1.305] - 2026-12-26

### Fixed

- Streamed Markdown keeps the nested-fence hold across indented paragraph lines so a carried opener widened by later inner fences matches one-shot rendering (#4083)

## [0.1.304] - 2026-12-25

### Fixed

- Streamed Markdown recognizes a quoted metadata delimiter following a quoted list item, matching one-shot rendering (#4081)

## [0.1.303] - 2026-12-25

### Fixed

- Streamed Markdown recognizes quoted metadata-block delimiters indented inside list items, matching one-shot rendering (#4079)

## [0.1.302] - 2026-12-25

### Fixed

- Streamed Markdown keeps a blockquote open across an unquoted setext-underline-like lazy continuation line, preserving ordered-list numbering and matching one-shot rendering (#4077)

## [0.1.301] - 2026-12-25

### Fixed

- Streamed Markdown boundary scanning keeps the carried nested-fence stack so pending lines parse like rendering, preventing un-widened fence openers and matching one-shot rendering (#4075)

## [0.1.300] - 2026-12-25

### Fixed

- Streamed Markdown keeps a deferred forward reference buffered across indented paragraph lines so a later quoted reference definition still resolves it, matching one-shot rendering (#4073)

## [0.1.299] - 2026-12-25

### Fixed

- Streamed Markdown delays releasing the nested-fence hold past the first paragraph after an HTML block ends, keeping a later-widened opener intact and matching one-shot rendering (#4071)

## [0.1.298] - 2026-12-25

### Fixed

- Streamed Markdown keeps a nested fence hold when an HTML block ends on a fence line, matching one-shot rendering (#4069)

## [0.1.297] - 2026-12-25

### Fixed

- Streamed Markdown recognizes quoted table headers that lazily continue a blockquote paragraph with wide indentation, keeping a following indented code block in one piece and matching one-shot rendering (#4066)

## [0.1.296] - 2026-12-25

### Fixed

- Streamed Markdown closes a footnote container list before a streamed fence, matching one-shot rendering (#4064)

## [0.1.295] - 2026-12-25

### Fixed

- Streamed Markdown detects a quoted metadata block after a nested blockquote closes, matching one-shot rendering (#4062)

## [0.1.294] - 2026-12-25

### Fixed

- Streamed Markdown keeps a quoted forward reference deferred across paragraph boundaries, matching one-shot rendering (#4060)

## [0.1.293] - 2026-12-25

### Fixed

- Streamed Markdown measures wide list-item padding before treating a line as a lazy paragraph continuation, keeping trailing HTML in the same block and matching one-shot rendering (#4056)

## [0.1.292] - 2026-12-25

### Fixed

- Auto-compaction now triggers on the latest request's context size (input plus cache tokens) instead of the lifetime cumulative total (#4052)
- Streamed Markdown keeps the metadata newline across a quoted empty footnote definition, matching one-shot rendering (#4053)

## [0.1.291] - 2026-12-25

### Fixed

- Streamed Markdown keeps metadata held across indented reference definitions, matching one-shot rendering (#4050)

## [0.1.290] - 2026-12-25

### Fixed

- Streamed Markdown continues a definition list after reference definitions, matching one-shot rendering (#4048)

## [0.1.289] - 2026-12-25

### Fixed

- Streamed Markdown defers nested fence boundaries before indented code, matching one-shot rendering (#4046)

## [0.1.288] - 2026-12-25

### Fixed

- Streamed Markdown strips blockquote markers from reference definitions, matching one-shot rendering (#4044)

## [0.1.287] - 2026-12-25

### Fixed

- Streamed Markdown keeps a chained footnote inline fence open, matching one-shot rendering (#4042)

## [0.1.286] - 2026-12-24

### Fixed

- Streamed Markdown keeps the metadata newline across chained empty footnote definitions, matching one-shot rendering (#4040)

## [0.1.285] - 2026-12-24

### Fixed

- Streamed Markdown keeps a forward reference deferred across complete block boundaries, matching one-shot rendering (#4038)

## [0.1.284] - 2026-12-24

### Fixed

- Streamed Markdown tracks inline footnote fences in stream boundaries, matching one-shot rendering (#4036)

## [0.1.283] - 2026-12-24

### Fixed

- Streamed Markdown keeps a deferred forward reference deferred across inline definition-like text, matching one-shot rendering (#4034)

## [0.1.282] - 2026-12-24

### Fixed

- Streamed Markdown keeps a container fence open across a dedented closing fence, matching one-shot rendering (#4032)

## [0.1.281] - 2026-12-24

### Fixed

- Streamed Markdown keeps a close-tag HTML block after a quoted wide list consistent with one-shot rendering (#4029)

## [0.1.280] - 2026-12-24

### Fixed

- Streamed Markdown keeps a deferred forward reference deferred across intervening link reference definitions, matching one-shot rendering (#4027)

## [0.1.279] - 2026-12-24

### Fixed

- Streamed Markdown keeps lazy continuation lines after a stale nested fence, matching one-shot rendering (#4025)

## [0.1.278] - 2026-12-24

### Fixed

- Streamed Markdown keeps an inline footnote list open after a paragraph so continued ordered numbering and indented code match one-shot rendering (#4023)

## [0.1.277] - 2026-12-24

### Fixed

- Streamed Markdown keeps a deferred forward reference deferred across complete HTML tags until its later reference definition, matching one-shot rendering (#4021)

## [0.1.276] - 2026-12-24

### Fixed

- Streamed Markdown preserves blockquote paragraph state for setext-like lines so a following ordered list keeps continued numbering, matching one-shot rendering (#4019)

## [0.1.275] - 2026-12-24

### Fixed

- Streamed Markdown keeps a rewritten fence open before a trailing line so the line stays inside the code block, matching one-shot rendering (#4017)

## [0.1.274] - 2026-12-24

### Fixed

- Streamed Markdown re-arms the nested fence hold on quoted fence lines so a quoted tilde fence streams identically to one-shot rendering (#4015)

## [0.1.273] - 2026-12-24

### Fixed

- Streamed Markdown keeps a deferred forward reference deferred across indented code blocks and a definition-like item until its later reference definition, matching one-shot rendering (#4013)

## [0.1.272] - 2026-12-24

### Fixed

- Streamed Markdown keeps a deferred forward reference across a trailing indented code block until its later reference definition, matching one-shot rendering (#4011)

## [0.1.271] - 2026-12-24

### Fixed

- Streamed Markdown keeps an inline footnote list open for a following definition-list continuation, matching one-shot rendering (#4009)

## [0.1.270] - 2026-12-24

### Fixed

- Streamed Markdown keeps a deferred forward reference deferred across table header rows until its later reference definition, matching one-shot rendering (#4007)

## [0.1.269] - 2026-12-24

### Fixed

- Streamed Markdown no longer lets an indented-code list item lazily continue into a following streamed HTML block, matching one-shot rendering (#4005)

## [0.1.268] - 2026-12-24

### Fixed

- Streamed Markdown keeps a deferred forward reference across indented code blocks and a tilde fence until its later reference definition, matching one-shot rendering (#4003)

## [0.1.267] - 2026-12-24

### Fixed

- Streamed Markdown keeps inline tab-indented footnote definition code in one text block across a blank line and tab-indented thematic break, matching one-shot rendering (#4001)

## [0.1.266] - 2026-12-24

### Fixed

- Streamed Markdown keeps a deferred forward reference inside the deferred region when an open fence or container follows, so a later reference definition still resolves it like one-shot rendering (#3999)

## [0.1.265] - 2026-12-24

### Fixed

- Streamed Markdown now keeps a deferred forward reference across list items and a fence until its later reference definition, matching one-shot rendering (#3997)

## [0.1.264] - 2026-12-24

### Fixed

- Streamed Markdown continuation detection for quoted list items now uses blockquote marker column-aware paragraph continuation checks, so an indented thematic break inside a quoted list continuation no longer emits a spurious break like one-shot rendering (#3995)

## [0.1.263] - 2026-12-23

### Fixed

- Streamed Markdown nested-fence hold now survives fence-like lines and block markers after a container/HTML block ends, so tilde fences after an HTML block render like one-shot markdown (#3993)

## [0.1.262] - 2026-12-23

### Fixed

- Streamed Markdown boundary scanning now clears quote paragraph and quote list-content indent state when entering indented code, so an indented list line after a backtick fence line stays in the same paragraph as one-shot rendering (#3991)

## [0.1.261] - 2026-12-23

### Fixed

- Streamed Markdown reference-definition parsing now measures indentation from the line itself after a preceding reference definition, so a tab-indented definition line after a lazy list continuation stays a definition like one-shot rendering (#3989)

## [0.1.260] - 2026-12-23

### Fixed

- Streamed Markdown metadata-block marker detection no longer treats a lazy continuation of an open blockquote paragraph as a metadata marker, so an indented backtick line after an ordered list blank stays in the prior text block like one-shot rendering (#3987)

## [0.1.259] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection now holds boundaries after an open normalized fence opener until the next complete line arrives and clears boundaries past the opener when a later fence line can widen it, so streamed output matches one-shot rendering (#3985)

## [0.1.258] - 2026-12-23

### Fixed

- Streamed Markdown quoted-table header detection now also requires the previous line cell count to match the delimiter cells, avoiding false lazy quoted table headers so streamed rendering matches one-shot (#3983)

## [0.1.257] - 2026-12-23

### Fixed

- Streamed Markdown nested-fence normalization now records which opener each line closed so safe-boundary tracking can keep the outer fence open when a closer rewrote a nested frame, making streamed rendering match one-shot rendering (#3981)

## [0.1.256] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection now defers the blank-line boundary after an open blockquote paragraph even when the blank line is empty (previously only whitespace-only), so a tab-indented paragraph continuation stays in one text block like one-shot rendering (#3979)

## [0.1.255] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection now carries the previous chunk nested-fence container state (list_stack/definition indent) into boundary scans, so backtick fence lines after an ordered reference sequence match one-shot rendering (#3977)

## [0.1.254] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection tracks empty footnote definitions as footnote_open and clears footnote_open at blank lines, so a themed break inside a footnote definition stays in the prior text block like one-shot rendering (#3975)

## [0.1.253] - 2026-12-23

### Fixed

- Streamed Markdown link reference definition detection measures container-relative indentation, so a tab-indented reference definition inside/after a container is suppressed like one-shot rendering (#3973)

## [0.1.252] - 2026-12-23

### Fixed

- Streamed Markdown container paragraph-continuation detection now treats a reference definition as paragraph content, so an indented backtick code fence after a blockquote definition opens a code block with its info string like one-shot rendering (#3971)

## [0.1.251] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection marks state after a reference definition as after_reference_definition and clears at_block_start, so a following type-7 HTML block or list marker sees the same state a normal definition produces and indented thematic break placement matches one-shot rendering (#3969)

## [0.1.250] - 2026-12-23

### Fixed

- Streamed Markdown quoted-table header detection now matches the previous line cell count against the delimiter cells, so a tab-indented dash blockquote table after a blank line renders as a list item table like one-shot rendering (#3967)

## [0.1.249] - 2026-12-23

### Fixed

- Streamed Markdown blockquote paragraph continuation measures indent relative to the enclosing list item content indent, so an indented backtick fence-like line stays in the prior text block and streamed matches one-shot rendering (#3965)

## [0.1.248] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection marks enclosing list items that have content when entering an indented code block, so nested list indentation for a following ordered item stays consistent with one-shot rendering (#3963)

## [0.1.247] - 2026-12-23

### Fixed

- Streamed Markdown nested-fence tracking only pushes fence-like content lines as openers when the normalization scan also treats them as openers, so a fence-like content line inside a fence cannot close the outer fence early and an indented tilde line stays inside the code block like one-shot rendering (#3961)

## [0.1.246] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection clears the blockquote block state when a list item closes at a dedented line, so an indented backtick continuation line after a blockquote list blank stays in the prior text block and streamed matches one-shot rendering (#3959)

## [0.1.245] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection now closes an empty list item across a deferred blank-line boundary when a following non-list line appears, so a trailing indented definition line stays in the rendered code block and streamed matches one-shot rendering (#3957)

## [0.1.244] - 2026-12-23

### Fixed

- Streamed Markdown safe-boundary detection tracks whether the previous line was actually recognized as an empty list marker line and treats a closed list item as a container block start, so indented thematic breaks after ordered items render the same as one-shot rendering (#3955)

## [0.1.243] - 2026-12-23

### Fixed

- Streamed Markdown blockquote table-header detection allows a lazily continued blockquote paragraph follower when the previous line has no blockquote marker, so an indented quote line after an ordered item stays in the prior text block and streamed matches one-shot rendering (#3953)

## [0.1.242] - 2026-12-22

### Fixed

- Streamed Markdown list-item block-content detection descends nested list-item content before checking for blank, thematic break, heading, fence, or HTML block starts, so a tilde fence-like continuation line stays in the prior text block and streamed matches one-shot rendering (#3951)

## [0.1.241] - 2026-12-22

### Fixed

- Streamed Markdown list-item continuation detection treats a list item whose content opens a fenced code block (including inside a blockquote) as a block of its own, so a trailing ordered-item line stays in the prior text block and streamed matches one-shot rendering (#3949)

## [0.1.240] - 2026-12-22

### Fixed

- Streamed Markdown safe-boundary detection defers a whitespace-only blank line after an open blockquote paragraph until the next non-blank line is known, keeping indented continuations inside the prior text block so streamed matches one-shot rendering (#3947)

## [0.1.239] - 2026-12-22

### Fixed

- Streamed Markdown safe-boundary detection no longer treats a thematic break inside a list/definition container as a block boundary, so indented fence-like paragraph continuations stay in one text block and streamed matches one-shot rendering (#3945)

## [0.1.238] - 2026-12-22

### Fixed

- Streamed Markdown deferred definition detection unwraps blockquote and list-item containers, so a trailing definition-like list item keeps pending shortcut references deferred and resolves them like one-shot rendering (#3943)

## [0.1.237] - 2026-12-22

### Fixed

- Streamed Markdown tracks GFM tables inside list items so header and delimiter lines end the item paragraph and body rows stay literal, keeping an ordered-item line after a fence in one text block like one-shot rendering (#3941)

## [0.1.236] - 2026-12-22

### Fixed

- Streamed Markdown resets quote paragraph state when a nested list item closes, so a nested blockquote does not lazily continue a dedented line and a tilde line after a nested fence stays in one text block like one-shot rendering (#3939)

## [0.1.235] - 2026-12-22

### Fixed

- Streamed Markdown keeps a list item blockquote content block open when it starts an HTML or fenced block, so a tilde line after indented backticks stays in one text block like one-shot rendering (#3937)

## [0.1.234] - 2026-12-22

### Fixed

- Streamed Markdown treats a list item whose content opens an HTML block like an empty item for paragraph continuation, so a blockquote HTML line after a tilde line stays in one text block like one-shot rendering (#3935)
- Serialized process-env mutations in tools tests with `env_guard` to stop Windows `STATUS_STACK_BUFFER_OVERRUN` crashes (#3934)

## [0.1.233] - 2026-12-22

### Fixed

- Streamed Markdown treats a list item whose content is only an ATX heading like an empty list item for paragraph continuation, so a blockquote backtick line after an indented tilde stays in one text block like one-shot rendering (#3932)

## [0.1.232] - 2026-12-22

### Fixed

- Streamed Markdown treats a line after empty list markers as a block start for HTML block openers, so a tilde-like line after indented backticks stays in one text block like one-shot rendering (#3930)

## [0.1.231] - 2026-12-22

### Fixed

- Streamed Markdown allows a list marker after empty list markers to interrupt paragraph continuation in container contexts, so a thematic break line after an HTML-comment continuation stays in one text block like one-shot rendering (#3928)

## [0.1.230] - 2026-12-22

### Fixed

- Streamed Markdown treats a newly opened blockquote level as a block start when checking HTML block openers inside quotes, so an HTML comment continuation in an ordered item after an indented tilde stays in one text block like one-shot rendering (#3925)

## [0.1.229] - 2026-12-22

### Fixed

- Streamed Markdown recognizes metadata block openers inside list and definition items (descending nested items and blockquote markers), so a blockquote thematic break line in an ordered item no longer renders as a spurious quote line (#3923)

## [0.1.228] - 2026-12-22

### Fixed

- Streamed Markdown only treats a pending chunk as link reference definitions when its leading block is a definition run, so a definition-like line after visible continuation text stays literal like one-shot rendering (#3921)

## [0.1.227] - 2026-12-22

### Fixed

- Streamed Markdown treats a list item containing only a thematic break like an empty list item for paragraph continuation, so an HTML comment continuation after indented backticks stays in one text block like one-shot rendering (#3919)

## [0.1.226] - 2026-12-22

### Fixed

- Streamed Markdown detects a fenced code block opened on a nested list item such as "- - ```" using the innermost nested content indent, keeping continuation text blocks open like one-shot rendering (#3917)

## [0.1.225] - 2026-12-22

### Fixed

- Streamed Markdown detects HTML block openers on nested list items such as "- - <!--" using the innermost nested content indent, keeping the continuation text block open like one-shot rendering (#3915)

## [0.1.224] - 2026-12-22

### Fixed

- list_item_content now treats a list item whose first line is blank (for example "-   ") as one column of padding, so streamed Markdown renders a nested dash list item after an indented fenced block like one-shot rendering (#3913)

## [0.1.223] - 2026-12-22

### Fixed

- Streamed Markdown keeps blockquote list-item continuation paragraphs open only when the list item content does not start a nested block such as an HTML or fenced code block, so a tilde line after a whitespace-only blank stays in one text block like one-shot rendering (#3911)

## [0.1.222] - 2026-12-22

### Fixed

- Streamed Markdown now keeps the stream hold while a fence opened on a continuation line inside a list or definition container stays open, so repeated nested quote fences widen the trailing fence opener to match one-shot rendering (#3909)

## [0.1.221] - 2026-12-22

### Fixed

- Streamed Markdown now treats an open nested fence stack that still needs an earlier opener widened as blocking, so repeated nested quote fences normalize the earlier opener to match one-shot rendering (#3907)

## [0.1.220] - 2026-12-22

### Fixed

- Streamed Markdown now treats the end of a blockquote opened in the previous line inside a container as a container block start, so an indented metadata delimiter after an ordered quote fence no longer emits a spurious dash and rendering matches one-shot (#3905)

## [0.1.219] - 2026-12-22

### Fixed

- Streamed Markdown now tracks nested list content indents for list items that begin with another list item on the same line, so an indented thematic break after a nested dash item and blank line no longer emits a spurious dash and rendering matches one-shot (#3903)

## [0.1.218] - 2026-12-22

### Fixed

- Streamed Markdown now preserves the quoted list-item content indent across lazily continued quoted paragraphs, so an indented ordered item and fence after a quoted list stay in the open block and match one-shot rendering (#3901)

## [0.1.217] - 2026-12-21

### Fixed

- Streamed Markdown now holds buffered unresolved reference labels until a matching definition arrives, the pending buffer reaches the deferred byte limit, or the stream flushes, matching one-shot resolution (#3899)

## [0.1.216] - 2026-12-21

### Fixed

- Streamed Markdown now keeps a repeated unresolved reference label deferred when releasing buffered content so a later reference definition still resolves it, matching one-shot rendering (#3897)

## [0.1.215] - 2026-12-21

### Fixed

- Streamed Markdown now remembers labels abandoned by a forced deferred release so a later reference definition still resolves the buffered reference, matching one-shot rendering (#3894)

### Documentation

- Documented Hopscotch embeddings setup for `claw-rag-service` in `docs/local-openai-compatible-providers.md` (#3895)

## [0.1.214] - 2026-12-21

### Fixed

- Streamed Markdown now re-arms the nested fence normalization hold on later fence lines, so a repeated nested quote fence sequence renders the same fence width as one-shot rendering (#3892)

## [0.1.213] - 2026-12-21

### Fixed

- Streamed Markdown now treats a line containing only empty list markers as leaving the enclosing container at a block start, so an indented metadata delimiter after an empty nested list item no longer emits an extra dash line and matches one-shot rendering (#3890)

## [0.1.212] - 2026-12-21

### Fixed

- Streamed Markdown now scans the definition block from the start when locating a safe boundary after a reference definition, keeping container state accurate so a thematic break after a text reference and quote fence stays inside the open block and matches one-shot rendering (#3888)

## [0.1.211] - 2026-12-21

### Fixed

- Streamed Markdown now clears the open quote fence block state when indented code begins, so a thematic break after a quoted reference definition and fence stays inside the open block and matches one-shot rendering (#3886)

## [0.1.210] - 2026-12-21

### Fixed

- Streamed Markdown now measures a deferred metadata block boundary before retiring the opener that a closing delimiter line closes, keeping dashes and fences after a nested list item and empty quote item in one block and matching one-shot rendering (#3884)

## [0.1.209] - 2026-12-21

### Fixed

- Streamed Markdown now treats an empty list item as unable to span a blank line, so a following indented ordered item and code fence stay in the same block and match one-shot rendering (#3882)

## [0.1.208] - 2026-12-21

### Fixed

- Streamed Markdown now preserves the quoted list-item content indent across lazy quote continuation lines, so an indented thematic break after a dash and quoted fence stays inside the open code block and matches one-shot rendering (#3880)

## [0.1.207] - 2026-12-21

### Fixed

- Streamed Markdown now keeps an indented dash and thematic break inside an open code block after a quoted list-item fence, matching one-shot rendering instead of splitting the block (#3878)

### Docs

- Documented BullModel as an OpenAI-compatible provider in `docs/local-openai-compatible-providers.md` (#3877)

## [0.1.206] - 2026-12-21

### Fixed

- Streamed Markdown now clears the open blockquote paragraph state when a nested list item closes, so a dedented line after the quoted list item ends the container and keeps the following indented code fence in the same block instead of splitting it (#3875)

## [0.1.205] - 2026-12-21

### Fixed

- Streamed Markdown now matches one-shot rendering for a thematic break line after a nested list item inside an ordered list and an empty ordered quote item, allowing a metadata block opener when the line indentation is less than the list paragraph term indent (#3873)

## [0.1.204] - 2026-12-21

### Fixed

- Streamed Markdown now treats a fenced code block inside an ordered list item blockquote as a non-paragraph nested block, so the fence sequence after it no longer streams an extra empty code block (#3871)

## [0.1.203] - 2026-12-21

### Fixed

- Streamed Markdown now renders a link reference definition line after an open paragraph as paragraph continuation text, matching one-shot rendering instead of dropping the line (#3869)

## [0.1.202] - 2026-12-21

### Fixed

- Streamed Markdown now keeps indented content inside an open blockquote paragraph, so a nested ordered list item after a tab-indented quote fence and HTML close tag streams with the same indentation as one-shot rendering (#3866)

## [0.1.201] - 2026-12-21

### Fixed

- Streamed Markdown now derives blockquote paragraph state from a list item content that starts a quote, so a separator after quote content and an HTML close tag streams like one-shot rendering without a spurious dashes block (#3864)

## [0.1.200] - 2026-12-21

### Fixed

- Streamed Markdown now detects footnote definitions using indentation relative to the open list container, so a footnote definition inside a nested list streams like one-shot rendering and a following table row is not separated by a stray blank line (#3862)

## [0.1.199] - 2026-12-21

### Fixed

- Streamed Markdown no longer treats a line after a reference definition as a setext heading underline, so an indented close tag after a blockquote, reference definition, and list streams unindented like one-shot rendering (#3860)

## [0.1.198] - 2026-12-21

### Fixed

- Streamed Markdown now treats a reference definition as a lazy continuation anchor, so a nested list item after a blockquote, reference definition, and table renders with the same indentation as one-shot rendering (#3858)

## [0.1.197] - 2026-12-20

### Fixed

- Streamed Markdown now keeps ordered-list numbering across an empty nested list item and fenced block, so a following item is numbered 2 as in one-shot rendering (#3856)

## [0.1.196] - 2026-12-20

### Fixed

- Streamed Markdown now lowers the container indent when a line closes a nested list item, so a following tab-indented blockquote and fence render the same as one-shot rendering (#3854)

## [0.1.195] - 2026-12-20

### Fixed

- Streamed Markdown now finds the open paragraph through nested list items when deciding lazy continuation, so a tab-indented separator after an ordered nested list and whitespace line renders as plain text, matching one-shot rendering (#3852)

## [0.1.194] - 2026-12-20

### Fixed

- Streamed Markdown now ends list containers correctly when a line after a quoted nested list is dedented or indented into an indented code block, so a table row after a fence streams identically to one-shot rendering (#3850)

## [0.1.193] - 2026-12-20

### Fixed

- Streamed Markdown now checks lazy list continuation against the surviving list container indent, so a tab-only line inside a fenced code block after nested lists streams identically to one-shot rendering (#3848)

## [0.1.192] - 2026-12-20

### Fixed

- Streamed Markdown now measures HTML block openers against the surviving list container, so a dedented list item and following tab-indented blockquote after an indented HTML tag inside a list item stream identically to one-shot rendering (#3846)

## [0.1.191] - 2026-12-20

### Fixed

- Streamed Markdown now detects HTML block openers inside list and definition item content consistently with one-shot parsing, so an indented fence after an HTML comment block stays closed and streaming matches one-shot rendering (#3844)

## [0.1.190] - 2026-12-20

### Fixed

- Streamed Markdown now treats tab-indented HTML block openers inside a list item as block starts, so inline HTML after an ordered list item with an empty blockquote and whitespace lines streams identically to one-shot rendering (#3842)

## [0.1.189] - 2026-12-20

### Fixed

- Streamed Markdown no longer adds a stray blank line before content that interrupts a fence after an ordered list item containing an empty blockquote and an indented list item; streaming now matches one-shot rendering (#3840)

## [0.1.188] - 2026-12-20

### Fixed

- Updated the Markdown parser dependency to 0.13.6 so rendering no longer panics on inputs such as a list containing a reference definition followed by a blank tab line; also removes stray blank lines around reference definitions inside lists and blockquotes (#3838)

## [0.1.187] - 2026-12-20

### Fixed

- Streamed Markdown now keeps an indented code block intact after empty nested list items before a tab-indented table line; streaming now matches one-shot rendering (#3836)

## [0.1.186] - 2026-12-20

### Fixed

- Streamed Markdown no longer inserts a stray blank line before content that interrupts a code fence inside an ordered list item followed by a whitespace-only line; streaming now matches one-shot rendering (#3834)

## [0.1.185] - 2026-12-20

### Fixed

- Streamed Markdown now treats an empty list item as starting a new block on the next line, so a following HTML block after indented code inside the item stays attached and rendering matches one-shot output (#3832)

## [0.1.184] - 2026-12-20

### Fixed

- Streamed Markdown now re-evaluates indented code at the surviving container level after a non-blank line closes a container, so a tab-indented code line after an empty list item stays in the same block and matches one-shot rendering (#3830)

## [0.1.183] - 2026-12-20

### Fixed

- Streamed Markdown now handles a deferred empty-list-item boundary before computing the container indent, so a dedented indented code block or metadata block after an empty list item is measured at the surviving container level and rendering matches one-shot output (#3828)

## [0.1.182] - 2026-12-20

### Fixed

- Streamed Markdown now consumes an open list or definition container indent before scanning blockquote markers, so a tab-indented quoted line inside a list does not split a following fence out of an outer code block and rendering matches one-shot output (#3826)

## [0.1.181] - 2026-12-20

### Fixed

- Streamed Markdown now mirrors pulldown-cmark container scanning for open blockquotes so a tab-indented quoted continuation after a quoted fence stays inside the same block, matching one-shot rendering (#3824)

## [0.1.180] - 2026-12-20

### Fixed

- Streamed Markdown now checks table-interrupt conditions against whitespace-stripped line content, so indented code or other indented block openers after a table end the table and render the same as one-shot output (#3822)

## [0.1.179] - 2026-12-20

### Fixed

- Streamed Markdown now recognizes metadata block openers inside list and definition containers and holds boundaries until the closing delimiter arrives, so indented metadata blocks inside lists render the same as one-shot output (#3820)

## [0.1.178] - 2026-12-20

### Fixed

- Streamed Markdown now clears a quoted fence state when the blockquote depth drops, so a metadata block after a quoted fence renders the same as one-shot output (#3818)

## [0.1.177] - 2026-12-20

### Fixed

- Streamed Markdown now measures tab indentation after blockquote markers from the correct column, so a quoted tab-indented fence boundary stays intact and continuation lines are not split into separate blocks (#3816)

## [0.1.176] - 2026-12-20

### Fixed

- Streamed Markdown now keeps lazy quoted definition markers from splitting a following indented fence out of a blockquote, matching one-shot rendering (#3814)

## [0.1.175] - 2026-12-20

### Fixed

- OpenAI-compatible API clients now refuse HTTP redirects (preventing credential/prompt replay) and handle benign null/blank error fields, null tool_calls, string/relay error envelopes, bounded error status codes, blank base-URL overrides, and HTML error bodies; docs add a Xindu gateway section (#3811)

## [0.1.174] - 2026-12-20

### Fixed

- Streamed Markdown now keeps continuation lines inside old-style footnote containers when a nested list or definition list spans blank lines, matching one-shot rendering (#3810)

## [0.1.173] - 2026-12-20

### Fixed

- Streamed Markdown now treats a fence opener dedented below an active list container as a top-level block start, so following blockquotes and lists render the same as one-shot output (#3808)

## [0.1.172] - 2026-12-20

### Fixed

- grep_search now expands brace groups in glob and glob_exclude filters, such as *.{ts,tsx}, so the filters match the same files as glob_search instead of silently returning nothing (#3806)

## [0.1.171] - 2026-12-19

### Fixed

- Streamed Markdown now defers rendering after a quoted metadata opener until a matching closing delimiter arrives (bounded by the deferred-buffer limit), so a quoted thematic break no longer leaks into output (#3804)

## [0.1.170] - 2026-12-19

### Fixed

- Streamed Markdown now handles block starts relative to the enclosing list-container indent, so indented code fences and thematic breaks inside lists no longer split streamed output early (#3802)

## [0.1.169] - 2026-12-19

### Fixed

- Streamed Markdown now preserves the correct indentation for indented code blocks inside list containers after a blank line (#3800)

## [0.1.168] - 2026-12-19

### Fixed

- Streamed Markdown now keeps indented list-like continuations in paragraphs so table lines render the same as one-shot output (#3798)

## [0.1.167] - 2026-12-19

### Fixed

- Streamed Markdown now keeps indented code blocks intact so list-like content inside them renders the same as one-shot output (#3796)

## [0.1.166] - 2026-12-19

### Fixed

- Streamed Markdown now keeps lazy setext-like lines inside list items so comment indentation renders the same as one-shot output (#3794)

## [0.1.165] - 2026-12-19

### Fixed

- Streamed Markdown now preserves whitespace-only lines so footnote/definition continuations render the same as one-shot output (#3792)

## [0.1.164] - 2026-12-19

### Fixed

- Streamed Markdown now keeps metadata blocks after reference definitions so thematic breaks render the same as one-shot output (#3789)

## [0.1.163] - 2026-12-19

### Fixed

- Streamed Markdown now keeps list indented paragraphs in container fences so closing fences render the same as one-shot output (#3787)

## [0.1.162] - 2026-12-19

### Fixed

- Streamed Markdown now keeps metadata with an empty footnote definition before a list so list items render the same as one-shot output (#3785)

## [0.1.161] - 2026-12-19

### Fixed

- Streamed Markdown now keeps definition-list continuations after code blocks so repeated definition items render the same as one-shot output (#3783)

## [0.1.160] - 2026-12-19

### Fixed

- Streamed Markdown now keeps list quote lazy continuations so a blank line between a task item and blockquote renders the same as one-shot output (#3781)

## [0.1.159] - 2026-12-19

### Fixed

- Streamed Markdown now preserves nested fence rewrites across chunks so closing fence lines render the same as one-shot output (#3779)

## [0.1.158] - 2026-12-19

### Fixed

- Streamed Markdown now keeps nested fence pairing across container ends so a closing fence line renders the same as one-shot output (#3777)

## [0.1.157] - 2026-12-19

### Fixed

- Streamed Markdown now keeps quote/footnote fences open so following footnote and thematic-break lines render inside the code block like one-shot output (#3775)

## [0.1.156] - 2026-12-19

### Fixed

- Streamed Markdown now keeps footnote definition continuations out of code blocks so a following tab-indented line renders the same as one-shot output (#3773)

## [0.1.155] - 2026-12-19

### Fixed

- Streamed Markdown now keeps ordered list numbering across a container fence before a sibling list item so a following item renders the same as one-shot output (#3770)

## [0.1.154] - 2026-12-19

### Fixed

- Streamed Markdown now ends an empty list item across a blank line before a nested item/fence so a following fence renders the same as one-shot output (#3768)

## [0.1.153] - 2026-12-19

### Fixed

- Streamed Markdown now ends a list before a footnote definition block so a following fence renders the same as one-shot output (#3766)

## [0.1.152] - 2026-12-19

### Fixed

- Streamed Markdown now keeps a definition-list code fence inside its container so a following top-level line is not enclosed in the fence, matching one-shot rendering (#3764)

## [0.1.151] - 2026-12-19

### Fixed

- Streamed Markdown now keeps an indented list item after an empty list item and whitespace-only line in the same list with continued numbering, matching one-shot rendering (#3762)

## [0.1.150] - 2026-12-19

### Fixed

- Streamed Markdown now resolves forward reference links after blockquote and fence blocks instead of printing them literally, matching one-shot rendering (#3758)

## [0.1.149] - 2026-12-19

### Fixed

- Streamed Markdown now keeps nested code-fence headers in HTML blocks intact and releases the stream hold when a stray unclosed fence container ends, matching one-shot rendering (#3757)

## [0.1.148] - 2026-12-19

### Fixed

- Streamed Markdown now keeps ordered list numbering across an empty list item followed by a whitespace-only line, matching one-shot rendering (#3755)

## [0.1.147] - 2026-12-19

### Fixed

- Streamed Markdown now closes empty list items on blank lines in stream boundaries so a fenced code block nested in a list item is not closed early, matching one-shot rendering (#3753)

## [0.1.146] - 2026-12-18

### Fixed

- Streamed Markdown now keeps a metadata block attached to the block that follows reference definitions instead of inserting an extra blank line, matching one-shot rendering (#3751)

## [0.1.145] - 2026-12-18

### Fixed

- Streamed Markdown now closes nested list items by content indent in stream boundaries so code fences nested in list items stay intact, matching one-shot rendering (#3747)

## [0.1.144] - 2026-12-18

### Fixed

- Streamed Markdown now keeps a fenced code block nested inside a definition list intact instead of closing it early, matching one-shot rendering (#3745)

## [0.1.143] - 2026-12-18

### Fixed

- Streamed Markdown now keeps a definition-list item after a tab-only line following an indented code line, matching one-shot rendering (#3742)

## [0.1.142] - 2026-12-18

### Fixed

- Streamed Markdown now resolves a forward [ref] link after an indented paragraph line instead of printing it literally, matching one-shot rendering (#3740)

## [0.1.141] - 2026-12-18

### Fixed

- Streamed Markdown now resolves a forward [ref] link in a paragraph when its definition follows a fenced code block, matching one-shot rendering (#3738)

## [0.1.140] - 2026-12-18

### Fixed

- Streamed Markdown now keeps an HTML block after a reference definition intact instead of inserting extra blank lines, matching one-shot rendering (#3735)

## [0.1.139] - 2026-12-18

### Fixed

- Streamed Markdown now keeps an HTML block like </pre> right after an empty list item intact instead of inserting an extra blank line, matching one-shot rendering (#3733)

## [0.1.138] - 2026-12-18

### Fixed

- Streamed Markdown no longer treats a [ref]: reference definition as a definition-list term, so a following fenced code block inside a definition list stays intact, matching one-shot rendering (#3731)

## [0.1.137] - 2026-12-18

### Fixed

- Streamed Markdown now recognizes list markers that close a preceding list container (for example 2) two after an indented 1. item) so following code fences stay intact, matching one-shot rendering (#3729)

## [0.1.136] - 2026-12-18

### Fixed

- Streamed Markdown now closes an empty list item before a following code fence so the fence stays outside the item, matching one-shot rendering (#3727)

## [0.1.135] - 2026-12-18

### Fixed

- Streamed Markdown now correctly resolves a [ref] link that follows a definition-list continuation instead of printing it literally, matching one-shot rendering (#3725)

## [0.1.134] - 2026-12-18

### Fixed

- Streamed Markdown now preserves runs of blank lines between blocks after a reference definition instead of collapsing them into one, matching one-shot rendering (#3723)

## [0.1.133] - 2026-12-18

### Fixed

- Streamed Markdown now preserves the leading blank line after a `[ref]:` reference definition when the following blank line is indented with a tab, matching one-shot rendering (#3721)

## [0.1.132] - 2026-12-18

### Fixed

- Streamed Markdown now resolves a forward `[ref]` link correctly when an indented paragraph continuation line and a whitespace-only line precede its definition, matching one-shot rendering (#3719)

## [0.1.131] - 2026-12-18

### Fixed

- Streamed Markdown now matches one-shot rendering when a metadata block followed a blockquote paragraph, keeping the separator newline correct instead of adding an extra blank line (#3717)

## [0.1.130] - 2026-12-18

### Fixed

- Streamed Markdown now resolves a `[ref]` forward link correctly when a thematic break and whitespace-only line precede its definition instead of emitting the literal reference (#3715)

## [0.1.129] - 2026-12-18

### Fixed

- Streamed Markdown now matches one-shot rendering when a code fence follows a colon paragraph (definition-list marker) that previously leaked the fence close early (#3713)

## [0.1.128] - 2026-12-18

### Fixed

- Streamed Markdown now matches one-shot block boundaries for lazy blockquote continuation where an unquoted list marker ends the quote, and for table header cell counts with escaped pipes or empty header cells (#3711)

## [0.1.127] - 2026-12-18

### Fixed

- Streamed Markdown keeps an ordered list item that follows a definition list at block-start semantics, so numbering matches one-shot rendering (#3709)

## [0.1.126] - 2026-12-17

### Fixed

- Streamed Markdown no longer leaks an indented `[^1]:` footnote definition as visible text when it follows a `[ref]:` link definition (#3707)

## [0.1.125] - 2026-12-17

### Fixed

- Streamed Markdown recognizes block starts after GFM tables, so list items that cannot interrupt a paragraph still start a new block after a table, matching one-shot rendering (#3705)

## [0.1.124] - 2026-12-17

### Fixed

- Streamed Markdown only lets a list item interrupt an open paragraph when CommonMark allows it (non-blank item; ordered list starts at 1), matching one-shot rendering (#3703)

## [0.1.123] - 2026-12-17

### Fixed

- Streamed Markdown only closes a fenced code block when the closing fence line has only ASCII spaces after the marker (a trailing tab keeps the fence open), matching one-shot rendering (#3701)

## [0.1.122] - 2026-12-17

### Fixed

- Streamed Markdown treats GFM tables inside blockquotes as block content so a following indented code block stays intact, matching one-shot rendering (#3699)

## [0.1.121] - 2026-12-17

### Fixed

- Streamed Markdown keeps an indented code block following a blockquote containing a fenced code or HTML block intact, matching one-shot rendering (#3697)

## [0.1.120] - 2026-12-17

### Fixed

- Streamed Markdown keeps multi-line link reference definitions and their indented continuation lines in the same block as one-shot rendering (#3695)

## [0.1.119] - 2026-12-17

### Fixed

- Streamed Markdown ends an HTML block opened inside a definition-list item when the definition-list container ends, matching one-shot rendering (#3693)

## [0.1.118] - 2026-12-17

### Fixed

- Streamed Markdown ends a fenced code block nested in a definition-list item when the definition-list container ends, matching one-shot rendering (#3691)

## [0.1.117] - 2026-12-17

### Fixed

- Streamed Markdown resolves forward link references whose definition spans multiple lines (URL on the next line), matching one-shot rendering (#3689)

## [0.1.116] - 2026-12-17

### Fixed

- Streamed Markdown ends an open list container before an unindented HTML block so a following indented fenced code block stays intact, matching one-shot rendering (#3687)

## [0.1.115] - 2026-12-17

### Fixed

- Streamed Markdown ends a fenced code block nested in a list when the list container ends, matching one-shot rendering (#3685)

## [0.1.114] - 2026-12-17

### Fixed

- Streamed Markdown matches raw HTML end tags case-sensitively (`</script>`, `</pre>`, `</style>`, `</textarea>`) like pulldown-cmark, so streaming matches one-shot rendering (#3683)

## [0.1.113] - 2026-12-17

### Fixed

- Streamed Markdown treats only ASCII Markdown whitespace as blank, so lines holding Unicode spaces like U+00A0/U+3000 remain prose content and match one-shot rendering (#3681)

## [0.1.112] - 2026-12-17

### Fixed

- Streamed Markdown now resolves reference links whose definitions arrive in later chunks (bounded deferral up to the next block boundary or 2 KiB), matching one-shot rendering (#3678)

## [0.1.111] - 2026-12-17

### Fixed

- Streamed Markdown preserves trailing horizontal whitespace at chunk boundaries until the next block, matching one-shot rendering (#3676)

## [0.1.110] - 2026-12-17

### Fixed

- Streamed Markdown keeps an indented code block after an empty footnote definition opener intact across blank lines, matching one-shot rendering (#3674)

## [0.1.109] - 2026-12-17

### Fixed

- Streamed Markdown display-math blocks (`$$`) no longer keep extra spacing from delimiter newlines and match one-shot rendering (#3672)

## [0.1.108] - 2026-12-17

### Fixed

- Streamed Markdown HTML blocks opened inside a list item now close when the list container ends, so following top-level HTML blocks render whole (#3670)

## [0.1.107] - 2026-12-17

### Fixed

- Streamed Markdown keeps YAML/plus metadata blocks (including blank lines inside them) in one piece matching one-shot rendering (#3668)

## [0.1.106] - 2026-12-17

### Fixed

- Streamed Markdown no longer treats a blockquote lazy continuation followed by an HTML-looking line as an HTML block that splits a fenced code block (#3666)

## [0.1.105] - 2026-12-17

### Fixed

- Streamed Markdown no longer treats a following `: def` line as a definition-list continuation after hidden blocks like HTML comments or empty blockquotes (#3664)

## [0.1.104] - 2026-12-17

### Fixed

- Streamed Markdown container fences now stay paired in terminal output (#3662)

## [0.1.103] - 2026-12-16

### Fixed

- Streamed Markdown definition fences now stay paired in terminal output (#3660)

## [0.1.102] - 2026-12-16

### Fixed

- Streamed Markdown list fences now stay paired in terminal output (#3658)

## [0.1.101] - 2026-12-16

### Fixed

- Streamed Markdown fenced code blocks now stay inside definition lists in terminal output (#3656)

## [0.1.100] - 2026-12-16

### Fixed

- Streamed Markdown indented code blocks now stay intact after blockquotes in terminal output (#3654)

## [0.1.99] - 2026-12-16

### Fixed

- Streamed Markdown indented code blocks now stay intact in terminal output (#3652)

## [0.1.98] - 2026-12-16

### Fixed

- Streamed Markdown ordered lists now keep numbering across lazy continuations in terminal output (#3650)

## [0.1.97] - 2026-12-16

### Fixed

- Streamed Markdown loose definition lists now stay attached in terminal output (#3648)

## [0.1.96] - 2026-12-16

### Fixed

- Streamed Markdown paragraphs now keep inline HTML tags literal in terminal output (#3646)

## [0.1.95] - 2026-12-16

### Fixed

- Streamed Markdown complete-tag HTML blocks are now kept literal in terminal output (#3644)

## [0.1.94] - 2026-12-16

### Fixed

- Streamed Markdown definition lists now stay inside streamed Markdown lists in terminal output (#3641)

## [0.1.93] - 2026-12-16

### Fixed

- Streamed Markdown block-tag HTML blocks are now kept literal in terminal output (#3639)

## [0.1.92] - 2026-12-16

### Fixed

- Streamed Markdown definition lists now stay together in terminal output (#3637)

## [0.1.91] - 2026-12-16

### Fixed

- Streamed Markdown lists now honor CommonMark wide list padding in terminal output (#3635)

## [0.1.90] - 2026-12-16

### Fixed

- Streamed Markdown lists now honor tab indentation in terminal output (#3633)

## [0.1.89] - 2026-12-16

### Fixed

- Streamed Markdown link reference definitions are now preserved in terminal output (#3631)

## [0.1.88] - 2026-12-16

### Fixed

- Streamed Markdown lists now stay nested across blank lines in terminal output (#3629)

## [0.1.87] - 2026-12-16

### Fixed

- Streamed Markdown definition lists are now separated from following blocks in terminal output (#3627)

## [0.1.86] - 2026-12-16

### Fixed

- Streamed Markdown HTML block content is now kept literal in terminal output (#3625)

## [0.1.85] - 2026-12-16

### Fixed

- Streamed nested Markdown fences now stay together in terminal output (#3623)

## [0.1.84] - 2026-12-16

### Fixed

- Streamed terminal output now upgrades every enclosing Markdown fence (#3621)

## [0.1.83] - 2026-12-16

### Fixed

- Streamed Markdown no longer emits trailing blank lines in terminal output (#3619)

## [0.1.82] - 2026-12-16

### Fixed

- Streamed Markdown HTML comments now stay hidden across blank lines in terminal output (#3617)

## [0.1.81] - 2026-12-15

### Fixed

- Multiline Markdown HTML comments are no longer rendered in terminal output (#3615)

## [0.1.80] - 2026-12-15

### Fixed

- Terminal output now preserves the blank line after Markdown HTML blocks (#3613)

## [0.1.79] - 2026-12-15

### Fixed

- Literal Markdown punctuation is now preserved in terminal output (#3611)

## [0.1.78] - 2026-12-15

### Fixed

- Markdown HTML comments are no longer rendered in terminal output (#3609)

## [0.1.77] - 2026-12-15

### Fixed

- Markdown image alt text is no longer rendered in terminal output (#3607)

## [0.1.76] - 2026-12-15

### Fixed

- Terminal output now preserves the blank line after Markdown horizontal rules (#3605)

## [0.1.75] - 2026-12-15

### Fixed

- Markdown link styles are now preserved across inline spans in terminal output (#3603)

## [0.1.74] - 2026-12-15

### Fixed

- Streamed Markdown now keeps indented code blocks intact across chunk boundaries in terminal output (#3601)

## [0.1.73] - 2026-12-14

### Fixed

- HTML and math in Markdown now preserve surrounding bold, italic, and strikethrough styles in terminal output (#3583)

## [0.1.72] - 2026-12-14

### Fixed

- Markdown footnote references now preserve surrounding bold, italic, and strikethrough styles in terminal output (#3581)

## [0.1.71] - 2026-12-14

### Fixed

- Markdown image markers now preserve surrounding bold, italic, and strikethrough styles in terminal output (#3578)

## [0.1.70] - 2026-12-14

### Fixed

- Terminal output no longer adds extra blank lines after Markdown headings (#3576)
- WebFetch omits script and style content from fetched HTML (#3577)

## [0.1.69] - 2026-12-14

### Fixed

- Terminal output no longer adds extra blank lines before Markdown headings (#3574)

## [0.1.68] - 2026-12-14

### Fixed

- Terminal output no longer adds extra blank lines after Markdown blockquotes (#3572)

## [0.1.67] - 2026-12-14

### Fixed

- Terminal output no longer adds extra blank lines after nested Markdown lists (#3570)
- Terminal output preserves Markdown bold and italic on inline code (#3569)

## [0.1.66] - 2026-12-14

### Fixed

- Terminal output preserves Markdown strikethrough on inline code (#3567)

## [0.1.65] - 2026-12-14

### Fixed

- Terminal output preserves Markdown strikethrough (#3565)

## [0.1.64] - 2026-12-14

### Fixed

- Streamed Markdown preserves paragraph breaks across chunk boundaries (#3563)

## [0.1.63] - 2026-12-14

### Fixed

- Markdown code fences retain syntax highlighting when metadata follows the language name (#3561)

## [0.1.62] - 2026-12-14

### Fixed

- Markdown code frame footers start on a new line even when the last line of code has no trailing newline (#3559)

## [0.1.61] - 2026-12-14

### Fixed

- Markdown table borders stay aligned when cells contain tabs (#3557)

## [0.1.60] - 2026-12-14

### Fixed

- Markdown table columns stay aligned when cells span multiple lines (#3555)

## [0.1.59] - 2026-12-14

### Fixed

- Newline entities in Markdown table links no longer duplicate blockquote markers (#3553)

## [0.1.58] - 2026-12-14

### Fixed

- Nested Markdown blockquotes now retain their depth after newline entities (#3551)

## [0.1.57] - 2026-12-13

### Fixed

- Markdown blockquotes now preserve quote markers across multiline inline HTML (#3548)

## [0.1.56] - 2026-12-13

### Fixed

- Multiline Markdown links now preserve blockquote markers (#3546)

## [0.1.55] - 2026-12-13

### Fixed

- Markdown blockquotes now preserve nested quote depth (#3544)

## [0.1.54] - 2026-12-13

### Fixed

- Markdown blockquotes now keep their quote markers across paragraph breaks (#3542)

## [0.1.53] - 2026-12-13

### Fixed

- Markdown blockquotes now keep their quote markers across line breaks (#3540)

## [0.1.52] - 2026-12-13

### Fixed

- Markdown tables now respect left, center, and right alignment markers in each column (#3538)

## [0.1.51] - 2026-12-13

### Fixed

- Tool call footers now match the displayed width of titles containing wide characters (#3536)

## [0.1.50] - 2026-12-13

### Fixed

- Markdown tables now align by terminal column width so wide characters no longer shift cell borders (#3534)

## [0.1.49] - 2026-12-13

### Fixed

- Warnings for repeated `--output-format` flags now stay on one line even when a value contains a newline (#3532)

## [0.1.48] - 2026-12-13

### Fixed

- JSON usage hints no longer include text from multiline arguments (#3529)
- Streamed Markdown now preserves partial lines across chunks (#3530)

## [0.1.47] - 2026-12-13

### Fixed

- JSON errors now preserve the full invalid `--output-format` value, including embedded newlines (#3527)

## [0.1.46] - 2026-12-13

### Security

- Allow rules can no longer override read-only or plan mode (#3413)
- The CLI ignores permission grants from untrusted project settings (#3415)

### Fixed

- `claw -v` now prints the local version, like `claw --version` (#3522)
- `edit_file` now reports the replacement count and file sizes in bytes before and after editing (#3523)
- The SDK now checks the client hello against the outgoing byte limit before connecting (#3524)

## [0.1.45] - 2026-12-13

### Fixed

- `claw-analog doctor` now excludes credentials, query strings, and fragments from the host it pings (#3515)
- The CLI now preserves dots in branch names read from `git status`, such as `release/1.2.3` (#3516)
- `read_file` now reports whether a byte or line limit shortened a summary in `file.truncatedBy` (#3517)

## [0.1.44] - 2026-12-13

### Fixed

- `read_file` now reports the full source file size in `file.totalBytes`, even when returning only selected lines (#3513)

## [0.1.43] - 2026-12-13

### Fixed

- `read_file` now preserves original line endings and trailing newlines in `:raw` output (#3511)

## [0.1.42] - 2026-12-13

### Fixed

- `read_file` now returns and counts only the requested lines for disjoint ranges such as `:2-4,8-10` (#3509)

## [0.1.41] - 2026-12-13

### Fixed

- `grep_search` now accepts the documented `paths` array to search multiple directories in one call (#3507)

## [0.1.40] - 2026-12-12

### Fixed

- `glob_search` now accepts the documented `paths` array to search multiple directories in one call (#3505)

## [0.1.39] - 2026-12-12

### Fixed

- `grep_search` now applies `head`, `tail`, or `both` truncation to the results remaining after `offset` (#3503)

## [0.1.38] - 2026-12-12

### Fixed

- `read_file` now honors `maxSummaryBytes` on paginated reads without splitting UTF-8 characters (#3499)
- `grep_search` now shows two lines before and after each match in content mode unless context is explicitly set (#3501)

## [0.1.37] - 2026-12-12

### Fixed

- `read_file` now honors the documented `maxSummaryLines` cap on paginated reads (#3497)

## [0.1.36] - 2026-12-12

### Fixed

- `edit_file` now accepts the documented `old_text` and `new_text` fields (#3495)

## [0.1.35] - 2026-12-12

### Fixed

- `edit_file` now replaces every occurrence when the documented `all` flag is set to `true` (#3493)

## [0.1.34] - 2026-12-12

### Fixed

- `grep_search` now skips files matching the documented `glob_exclude` patterns (#3490)

## [0.1.33] - 2026-12-12

### Fixed

- `grep_search` now honors the documented `file_type` filter (#3488)

## [0.1.32] - 2026-12-12

### Fixed

- `glob_search` now honors the documented `limit` parameter and reports when more files matched than were returned (#3487)

## [0.1.31] - 2026-12-12

### Security

- `claw` now ignores `mcpServers` in project `.claw.json` and `.claw/settings.json` files. Move reviewed servers to `~/.claw/settings.json` or an untracked `.claw/settings.local.json` (#3416)

### Fixed

- `grep_search` now honors the documented `limit` parameter as an alias for `head_limit` (#3484)
- `glob_search` now honors `hidden: false` to skip dotfiles and dot directories. `true` remains the default (#3485)

## [0.1.30] - 2026-12-12

### Fixed

- `grep_search` now honors the documented `i` flag for case-insensitive searches, alongside `-i` (#3482)

## [0.1.29] - 2026-12-12

### Fixed

- API: SSE frames now stay in order when a stream mixes LF and CRLF delimiters (#3479)
- `read_file`: colon-prefixed selectors are now honored (#3480)

## [0.1.28] - 2026-12-12

### Fixed

- ToolSearch: required terms now match snake_case tool names, so `+web_fetch web_search` returns only WebFetch (#3477)

## [0.1.27] - 2026-12-12

### Fixed

- agents: TOML string values are read when written without spaces around =, with a trailing comment, as literal strings, or with escapes (#3472)
- PDF extraction: literal strings decode \b, \f and backslash line continuations (#3473)
- WebFetch: numeric character references such as &#039; and &#x27; in fetched HTML are decoded (#3474)

## [0.1.26] - 2026-12-12

### Fixed

- claw-analog doctor: a bracketed IPv6 host without a port, such as http://[::1], resolves without its brackets (#3466)
- .env: inline comments after a value are dropped, and a # inside quotes or within a word is kept (#3467)
- MCP stdio: frame headers ended by a bare newline are accepted (#3468)
- grep_search: glob filters that name a directory, such as src/*.rs, match paths relative to the search root (#3470, fixes #3469)

## [0.1.25] - 2026-12-12

### Fixed

- hooks: a wildcard matcher anchors its last part to the end of the tool name, so *_read matches foo_read_read (#3461)
- MCP: malformed percent escapes in CCR proxy URLs stay literal instead of panicking or mis-decoding (#3462)
- PowerShell: the -Path argument is found at the right offset when the command holds characters whose lowercase form has a different length (#3464)

## [0.1.24] - 2026-12-11

### Fixed

- WebFetch: the page title is found correctly when lowercasing changes a character's byte length (#3458)
- stale-base check: an annotated tag as the expected base resolves to its commit (#3459)
- git context: staged files with non-ASCII names are listed unquoted (#3460)

## [0.1.23] - 2026-12-11

### Fixed

- WebFetch: plain http to the IPv6 loopback [::1] is no longer upgraded to https (#3453)
- WebFetch: HTML entities are decoded once, so escaped text such as &amp;lt; stays &lt; (#3455)
- PDF text extraction: TJ strings after an escaped open paren are no longer dropped (#3456)

## [0.1.22] - 2026-12-11

### Fixed

- usage: cumulative token counts saturate instead of overflowing in long sessions (#3449)
- bash validation: git global option values (git -C /repo status) are no longer taken as the subcommand, and git -c / --config-env is never treated as read-only (#3450)
- compaction: a stray </analysis> before the analysis block no longer keeps the block in the summary (#3452)

## [0.1.21] - 2026-12-11

### Fixed

- read_file conflicts selector: a ||||||| line after the separator is content, not a base marker (#3445)
- grep_search: $ matches before CRLF line endings in count and multiline modes (#3446)
- compaction: key files keep their ./ and ../ prefixes in summaries (#3447)

## [0.1.20] - 2026-12-11

### Changed

- glob_search: * and ? no longer cross directory separators; use **/ to recurse, as in a shell or ripgrep (#3443)

### Fixed

- grep_search: ^ and $ anchor to each line in count and multiline modes (#3441)
- write_file: overwriting an existing non-UTF-8 file reports kind update instead of create (#3444)

## [0.1.19] - 2026-12-11

### Fixed

- bash validation: an empty env assignment (FOO= rm -rf x) no longer hides the real command from read-only checks (#3431)
- bash validation: sudo option values (sudo -u root rm ...) are skipped when finding the inner command (#3432)
- bash validation: read-only mode blocks combined and long sed in-place flags (-ni, -Ei.bak, --in-place) (#3433)
- read selectors: selecting lines from an empty file returns nothing instead of a phantom line (#3434)
- grep_search: overlapping context lines are printed once (#3436)
- grep_search: multiline patterns match across lines (#3437)
- glob_search: base directories containing glob characters such as app/[id] are matched literally (#3438)
- glob_search: brace groups after an unclosed brace are expanded (#3439)
- read_file conflicts selector: an unterminated conflict start no longer swallows the next block (#3440)

## [0.1.18] - 2026-12-11

### Fixed

- json: JsonValue::parse decodes an escaped UTF-16 surrogate pair (e.g. \ud83d\ude00) as one character instead of rejecting it (#3428)
- read selectors: a huge start+count or a range ending at usize::MAX no longer overflows (debug panic / empty release read) and reads to end of file (#3429)
- glob_search: nested brace groups such as *.{rs,{toml,md}} expand correctly (#3430)

### Changed

- Documentation: document bf16.ai (#3424), Lunomi (#3425) and Atlara (#3427) OpenAI-compatible setup

## [0.1.17] - 2026-12-08

### Fixed

- bash: a command is now killed when its timeout fires instead of running on (#3421)
- edit_file: rejects an empty old_string with InvalidInput instead of inserting new_string between every character or prepending it (#3422)

## [0.1.16] - 2026-11-27

### Fixed

- Hooks no longer fail with BrokenPipe when a hook exits without reading a stdin payload larger than the pipe buffer (#3410)

## [0.1.15] - 2026-11-27

### Added

- Outbound extra-headers hook for AnthropicClient, OpenAiCompatClient, and ProviderClient to add custom headers to model requests (#3407)

### Changed

- Documentation: document WorldRouter OpenAI-compatible gateway setup (d53a0882)
- Documentation: document onomeo OpenAI-compatible gateway setup (#3399)
- Documentation: document Straitly OpenAI-compatible gateway setup (#3400)
- Documentation: document TeamoRouter OpenAI-compatible gateway setup (#3402)
- Documentation: document TrustedRouter OpenAI-compatible gateway setup (#3403)
- Documentation: rename UberLLM to MartLLM in gateway setup documentation (#3405)

### Internal/Tests

- Windows ARM64 bash test timeout hardening (#3406)

## [0.1.14] - 2026-11-23

### Fixed

- Respect configured output token limits in message requests (#3385)
- Match CRLF line endings in edit_file tool (#3387)
- Prune heavy directories in grep_search to improve query performance (#3388)

### Added

- Gemini and OpenAI pro and long-context pricing tiers for token usage calculations (#3389)
- Expose selector in read_file schema to enable iteration over file sections (#3395)
- Windows ARM64 CI build and test support (#3393)

### Changed

- Documentation: list deja-vu in ecosystem section (#3390)
- Documentation: document HopBase OpenAI-compatible gateway setup (#3384)
- Documentation: document Standard Compute OpenAI-compatible gateway setup (#3383)
- Documentation: document UberLLM OpenAI-compatible gateway setup (#3391)

## [0.1.13] - 2026-11-09

### Fixed

- Anthropic and OpenAI-compatible providers now retry HTTP 529 (overloaded) responses and transient gateway HTTP 400 responses (empty or unparseable body, connection reset, broken pipe, empty reply) with the existing bounded backoff, instead of failing the request immediately (#3381)

## [0.1.12] - 2026-11-08

### Fixed

- Git Bash discovery works when only Git's `cmd` directory is on `PATH` (#3378)
- REPL and PowerShell executables resolve from `PATH`, honoring Windows `PATHEXT` (#3378)
- Quoted hook and plugin script paths containing spaces are preserved through `cmd /D /S /C` (#3378)
- Windows verbatim and native paths are handled correctly in glob matching and workspace-containment checks (#3378)
- OAuth PKCE and state use OS-backed randomness instead of `/dev/urandom` (#3378)

### Changed

- Windows hooks now run with `cmd /D`, which disables AutoRun (#3378)
- CI runs the full Rust workspace test suite on Windows (#3378)

## [0.1.11] - 2026-11-04

### Fixed

- NotebookEdit no longer reuses an existing cell id for a newly inserted cell after a cell has been deleted, so later edits by id target the intended cell (#3371)

## [0.1.10] - 2026-11-02

### Fixed

- RemoteTrigger no longer panics when a webhook response over 8 KiB has a multibyte character across the truncation point; it is now cut on a character boundary (#3369)

## [0.1.9] - 2026-10-29

### Fixed

- Trident compaction no longer leaves orphaned tool_result blocks after superseding a file tool use, which made providers reject auto-compact retries with HTTP 400 (#3367)

## [0.1.8] - 2026-10-23

### Fixed

- Web search error handling: explicit 'Web search unavailable (HTTP N)' error on non-2xx responses instead of junk results (#3365)
- Web search result filtering: drop links back to search engine host (#3365)

## [0.1.7] - 2026-10-19

### Added

- Parallel tool-result pairing with concurrent execution support
- Explicit session model naming in system prompt for clarity
- Custom OpenAI provider namespace support (separate environment variables)

### Fixed

- Stop duplicating thinking blocks in streamed responses (#3355)
- Non-UTF-8 environment variable handling to skip instead of panic (#3356)
- Parallel tool-result ordering by call index to fix provider 400 errors (#3360, #3361)
- Windows build cfg-gating for non-Windows hook Path import (#3302)

### Changed

- Updated Anthropic and DeepSeek model pricing (#3357)
- Updated OpenAI, X.AI, and DashScope model pricing (#3358)
- Enhanced credential hint for non-Anthropic ANTHROPIC_BASE_URL usage
- Terminal-scope path length limit enforcement

### Known Limitations

- ACP / Zed integration is not yet implemented (status stub available via `claw acp`)
- Python porting workspace is for reference only, not used in production

## [0.1.6] - 2026-10-13

### Added

- SDK session lifecycle management with session reconciliation and recovery

### Fixed

- Session lifecycle outcome serialization and preservation in recovery workflows

## [0.1.5] - 2026-10-13

### Added

- CLI turn interruption: press Esc to interrupt running turns and cancel in-flight model requests
- Custom OpenAI provider namespace with separate environment variables for multi-tenant scenarios
- `/tools` and `/info` slash commands for command discovery and runtime information
- Team enhancements: subagentModel accessor chain and parallel tool execution support
- Configuration options for concurrent tool calls and parallel subagent execution (`maxParallelToolCalls`, `maxConcurrentAgents`)
- Per-team subagent concurrency control via AgentGate
- SDK operation registry with schema validation for extensible operation handling
- Bundled skills registry and skill chaining support for skill composition
- Per-session settings override with schema validation
- WebSocket client transport completion for SDK wire protocol support

### Fixed

- Turn interruption signal handling for graceful cancellation of in-flight requests
- Markdown streaming block spacing in CLI output
- Spinner restoration for proper is_terminal() check in run_turn
- Model token limit catch-all to return None for unknown models instead of panicking
- Parallel tool result ordering by call index with fan-out capping
- Workspace unsafe_code=forbid restoration across all crates
- TaskClaim TOCTOU (time-of-check-time-of-use) vulnerability
- TUI dependency removal and claw-rag-service compilation on non-Linux platforms
- Clippy lint violations in trident, compact, and claw-rag-service crates
- PermissionMode comparison to use explicit .covers() method instead of direct operators
- OPENAI_BASE_URL environment isolation in provider hint tests

### Changed

- Enhanced permission mode checking for consistency and clarity
- Improved team and concurrent agent configuration schema
- Refactored slash command processing for /tools and /info implementations

### Known Limitations

- ACP / Zed integration is not yet implemented (status stub available via `claw acp`)
- Python porting workspace is for reference only, not used in production

## [0.1.4] - 2026-10-13

### Added

- GJC-compatible line range selectors for read_file tool (`:50-200`, `:50+150` syntax)
- GJC-compatible `:conflicts` selector for git merge conflict detection
- SDK wire transport with WebSocket support
- Nix flake development environment
- Persistent provider configuration loading
- Pagination support for large read_file results
- Comprehensive GJC compatibility documentation and analysis

### Fixed

- Windows path containment checks for security boundary enforcement
- Git bash detection on Windows with proper probe caching
- Unresolvable path denial to prevent escape attempts
- Auto-compaction context window measurement
- Tool result preservation on failed turns
- Model stall recovery without tool calls
- Streaming markdown formatting with preserved block separators
- Local model validation bypass generalization beyond Ollama
- Release artifact checksums on macOS and Linux
- Duplicate assistant text rendering
- Workspace slash command wire-up

### Changed

- Enhanced path scope validation for multiple Windows path spellings
- Improved error handling and configuration defaults
- Upgraded GitHub Actions to immutable commit SHAs for CI security

### Known Limitations

- ACP / Zed integration is not yet implemented (status stub available via `claw acp`)
- Python porting workspace is for reference only, not used in production

## [0.1.3] - 2026-10-13

This is the first public binary release of Claw Code.

### Added

- Initial binary release for Linux x64, macOS arm64, and Windows x64
- Full CLI implementation with session persistence and MCP support
- Multi-provider support: Anthropic Claude, OpenAI, X.AI Grok, and OpenAI-compatible providers (Ollama, llama.cpp, vLLM)
- 55 built-in tools: Bash, file I/O, editing, search, web access, agent delegation, and more
- 120+ slash commands for configuration, help, and system operations
- Permission system with support for workspace-write, read-only, and prompt-mode enforcement
- Plugin system with manifest-driven plugin installation and management
- Comprehensive session management with configuration loading and persistence
- Dogfood build with build-time git provenance tracking

### Fixed

- Fixed duplicate assistant text in message rendering
- Fixed Windows workspace path compatibility (support for multiple Windows path spellings)
- Fixed session_id path traversal vulnerability in session store
- Fixed untrusted project hooks in read-only mode
- Fixed permission privilege ladder to use explicit rank ordering
- Fixed Windows extended-path boundary handling
- Fixed output ownership reporting on auto-compact retry paths

### Changed

- Reorganized permission system for improved clarity and consistency
- Enhanced configuration system to support persistent provider configuration
- Improved error handling and reporting throughout the runtime

### Known Limitations

- ACP / Zed integration is not yet implemented (status stub available via `claw acp`)
- Python porting workspace is for reference only, not used in production

## Pre-release

This project has been in development as an agent-managed exhibit. Previous work is tracked in git history.
