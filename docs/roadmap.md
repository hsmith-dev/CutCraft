# Roadmap

What a professional editor does, in CutCraft's own words, and how much of each is built. "Built" means it works from the window and the command line and has tests. Nothing here is marked built that is not.

| Area | Capability | State |
| --- | --- | --- |
| Library | Libraries of events holding media and sequences, saved as one `.cutcraft` file written in one step | Built |
| Library | Media described by hand (`cutcraft-cli add-media`) | Built |
| Library | Media read from files: length, picture size, frame rate, sound layout | Not started (`craft-media`, `craft-media-source`) |
| Library | Keywords, favourite and rejected ratings, filtered collections | Model only: stored, no interface |
| Sequence | Trackless spine that ripples; gaps as nodes; nodes attached in lanes above and below | Built |
| Sequence | Append, insert, overwrite, attach | Built |
| Sequence | Delete (ripple), lift (leave a gap), cut at the playhead | Built |
| Sequence | Trim either edge, roll a cut, slip media, reorder the spine, move attached nodes | Built in the engine; the window has trim and slip buttons, no dragging yet |
| Sequence | Slide edits, three-point edits from marked ranges | Not started |
| Sequence | Unlimited undo and redo | Built (200 steps) |
| Sequence | Markers on nodes | Engine only |
| Sequence | Nested sequences, alternate takes in one node, grouped camera angles | Not started |
| Sequence | Secondary rows of attached nodes that ripple among themselves | Not started |
| Playback | Picture and sound playback, scrubbing under the pointer | Not started (`craft-video`, `craft-audio`, `craft-timeline`'s clock and frame server) |
| Picture | Opacity | Stored and exchanged; not rendered |
| Picture | Position, scale, rotation, crop, keyframes | Not started |
| Picture | Transitions | Not started; dropped on import, with a note |
| Picture | Colour correction, scopes, looks | Not started (`craft-scopes`, `craft-cms`) |
| Picture | Titles | Text only: stored, not rendered; not carried by FCPXML, with a note |
| Picture | Speed changes, freeze frames | Not started; dropped on import, with a note |
| Sound | Gain per node | Stored and exchanged; not rendered |
| Sound | Roles for sorting and exporting stems | Free-text label only |
| Sound | Fades, keyframed levels, effects, meters | Not started |
| Exchange | FCPXML 1.9–1.11 and OpenTimelineIO, read and written, with a note for everything not carried | Built |
| Exchange | Edit decision lists, AAF | Not started (`craft-timeline`, `craft-aaf`) |
| Output | Rendering a sequence to a movie file | Not started |
| Interface | Shelf, node settings, sequence view, status line | Built, plain |
| Interface | File dialogs, menus, keyboard commands through the Craft command registry, docking | Not started: file names are typed |
| Interface | Translation, screen-reader names for the sequence view | Not started |
| Automation | Every edit as JSON from the command line | Built |
| Automation | MCP entry point confined to read and write roots | Not started |
