# Clean room

CutCraft is a video editor written from scratch. It does what editors of its kind do; it contains none of their code, artwork, sounds, presets, interface text or interface layout.

## The rule

No one who writes code, assets or documentation for CutCraft may:

- disassemble, decompile, dump the classes or strings of, or otherwise inspect the binary of a proprietary editor;
- open a proprietary editor's application bundle, plug-ins, templates, effects, fonts, sounds or localisation files;
- copy a proprietary editor's icons, artwork, window layout or wording, or use its trademarked product and feature names for CutCraft's own features;
- read GPL, LGPL or AGPL source.

A person or agent who operates a proprietary editor to see how it behaves may only write a behaviour specification, in their own words, and may not write code here. A person or agent who writes code here works from that specification and the sources below, never from the application.

## What CutCraft is written from

- Published specifications and standards, and vendors' own published format documents. The FCPXML and OpenTimelineIO readers and writers are `craft-timeline`'s; CutCraft calls them and adds no format code of its own.
- Published user documentation, read as a description of what an editor does, restated in our own words.
- General knowledge of film and video editing: ripple, roll, slip and slide edits, insert and overwrite, three-point editing and the like are the craft's common vocabulary and belong to no product.
- The [Craft libraries](https://github.com/storytold/craft-libs), under their MIT OR Apache-2.0 licence.

## Record

| Date | What | Sources |
| --- | --- | --- |
| 2026-12-29 | The trackless sequence model, its edits and their rules (`crates/cutcraft-doc`) | Designed here from the general editing vocabulary above. No application was run or inspected. |
| 2026-12-29 | Timeline interchange (`cutcraft_doc::interchange`) | `craft-timeline`'s public API and module documentation at the pinned rev. |
| 2026-12-29 | The window (`apps/cutcraft`) | Our own layout, on the Craft framework's theme. |

A request to this project to reverse-engineer an installed proprietary editor was declined before any work began; no part of that application was opened.

## When something is not clean

Stop, write down what was seen and where, and tell the maintainer. Code written afterwards by the same person for the same part is suspect until the maintainer decides whether someone else re-derives it or it is dropped.
