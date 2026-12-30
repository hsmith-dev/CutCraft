# Roadmap

What a professional editor does, in CutCraft's own words, and how much of each is built. "Built" means it works from the window and the command line and has tests. Nothing here is marked built that is not.

| Area | Capability | State |
| --- | --- | --- |
| Library | Libraries of events holding media and sequences, saved as one `.cutcraft` file written in one step | Built |
| Library | Media described by hand (`cutcraft-cli add-media --seconds`) | Built |
| Library | MP4 and QuickTime files read for their length, picture size, frame rate and sound layout | Built |
| Library | Sound files (WAV, AIFF, MP3) as media | Done |
| Library | Still pictures (8-bit PNG, JPEG) as media | Done; a still counts as an hour of media, and is decoded whole when it is added |
| Library | Other containers (Matroska, MXF, AVI, transport streams), other still formats | Not started (`craft-media`) |
| Library | Media marked as a favourite or rejected, with keywords, and found by them | Done: marked on the shelf, from the command line (`sort`) and by an agent; the shelf lists what a search of names and keywords finds, and can leave out what is rejected. Marks are for whole media, not parts of it, and no search is kept as a collection |
| Sequence | Trackless spine that ripples; gaps as nodes; nodes attached in lanes above and below | Built |
| Sequence | Append, insert, overwrite, attach | Built |
| Sequence | Delete (ripple), lift (leave a gap), cut at the playhead | Built |
| Sequence | Trim either edge, roll a cut, slip media, reorder the spine, move attached nodes | Built. In the window: drag an edge to trim, drag a spine node onto another to reorder, drag an attached node to move it or change its lane; each drag is one step to undo. With Alt held, dragging an edge rolls the cut there and dragging a node slips its media. The node does not follow the pointer while dragged: a line shows where it will go |
| Sequence | A marked part of media put into the sequence | Done in the window: the chosen media's From and To on the shelf say what Append, Insert, Overwrite and Attach put in. Typed or dragged as numbers, not marked while watching the media |
| Sequence | A node slid between its neighbours | Done as an edit, and in the window with the comma and full stop keys, a frame at a time (Shift: ten). Not by dragging |
| Sequence | A marked stretch of the sequence taken away, closing up or leaving a gap | Done: marked at the playhead (I and O, or the buttons), shown as a band, removed with Delete. Media is not yet fitted to a marked stretch |
| Sequence | Unlimited undo and redo | Built (200 steps) |
| Sequence | Markers on nodes | Done: added at the playhead (M), shown in the timeline, named, listed and removed in the inspector |
| Sequence | A sequence used as media inside another of its event | Done: picture and sound, following the changes made inside. It is named by its place in the event, and timeline documents carry it as media without a file |
| Sequence | Alternate takes in one node | Done: a node keeps other media or titles as takes and shows the one chosen, keeping its place and settings. Timeline documents keep only the take shown, with a note |
| Sequence | Media grouped as angles of one moment, and a node switched between them | Done: media of an event is grouped, each angle lined up by where the group starts in it; a node on the group shows one angle and sounds that one or another, and is cut and switched like any node. Grouped on the shelf, from the command line (`group`) and by an agent. Angles are lined up by hand as numbers, or by what their sound has in common when grouped ("Group by sound", `group --by-sound`, `bySound`), which reads each file whole while the window waits and refuses when the sound is not clearly the same; not by timecode. They are not shown side by side to switch between while playing. Timeline documents carry the angle shown, as plain media, with a note |
| Sequence | Secondary rows of attached nodes that ripple among themselves | Not started |
| Playback | The frame at the playhead, from H.264, HEVC and ProRes in MP4 and QuickTime files | Built: rendered on the interface thread at the preview's size |
| Playback | Play and pause | Built. Frames are made off the window's thread, and a frame that comes too late is skipped; The frames it has made are kept, up to 512 MB of picture, until the sequence changes, and the frames after the one showing are made ahead. Still made on the processor at the preview's size, with no measurement yet of how fast real footage plays |
| Playback | Sound in the window | Built: the mix plays through the default output while the sequence plays, and the playhead follows what has been heard. A file's sound is read whole before its first note, so a long file starts late. Tested against a real output only with silence; nobody has listened to it yet |
| Playback | Pictures layered from the spine up by opacity, each scaled to fit the sequence's frame | Built (`cutcraft-render`) |
| Picture | Opacity | Built |
| Picture | Placement in the frame, size, turn and crop per node | Built: in frames, exports, the window's inspector and edits. Not kept by FCPXML (reported); kept by OpenTimelineIO |
| Picture | Keyframes for a node's place, size, angle and opacity | Done, moving evenly between keyframes; they survive cuts, trims and speed changes. FCPXML does not keep them |
| Picture | Moves between keyframes that start and stop gently | Done, as one setting for the node's whole move |
| Picture | Keyframes for crop and colour, easing chosen per keyframe, and paths that curve | Not started |
| Picture | Dissolve between neighbours on the spine, centred on the cut, picture and sound; fade in and out per node | Built. The picture coming in is laid over the one going out, so a see-through picture coming in does not fade the other away. Transitions in imported documents are dropped, with a note |
| Picture | Other ways in across a cut: a wipe or a slide from any edge of the frame, dip to black | Done; the sound crosses evenly in all of them. Other shapes (circles, clock hands, soft edges): not started |
| Picture | Exposure, contrast, saturation and warmth of a node | Done, on 8-bit pictures taken as sRGB; FCPXML does not keep them |
| Picture | Scopes of the frame at the playhead, beside the preview: waveform, parade, histogram, vectorscope | Done (`craft-scopes`), one at a time. Checked by where each is lit, not yet by eye |
| Picture | The colour of a node's shadows, midtones and highlights | Done: red, green and blue of each, worked as the offset, power and slope of an ASC colour decision list, set as numbers in the inspector or as an edit. No wheels to drag, and decision lists are not read or written as files yet |
| Picture | Colour curves, looks, colour management | Not started (`craft-cms`) |
| Picture | Effects on a node's picture | Done for five, in any order and number up to eight: blur, mirror, flip, invert and vignette. Worked on the processor for every frame, so a blur slows the preview. Kept by OpenTimelineIO only. No keying, masks, stabilising or tracking, and no effects from outside |
| Picture | Titles | Text drawn in frames and exports, in a chosen colour, set left, centred or right, with a dark line around the letters, a soft shadow and a dark plate behind if wanted; placed and sized like any picture. One built-in font (Ubuntu Light), no shaping, so joining and right-to-left scripts do not set correctly; characters the font lacks are left out and reported. No choice of font or weight, and the line and shadow are always dark. Not carried by FCPXML, with a note |
| Picture | A node's media played faster or slower, at one speed | Done, from a twentieth to twenty times; frames are repeated or skipped, not blended, and sound goes higher or lower with the speed |
| Picture | A node's media played backwards | Done: the same media in the same time from its end to its start, picture and sound, through cuts, trims, rolls and dissolves, and kept by both timeline documents. Checked by frames and by sound in trials, not yet by eye or ear |
| Picture | A frame held still | Done: the frame the spine shows at a moment is held for as long as wanted, in silence, as a node of its own that trims without limit and slips to another frame; kept by both timeline documents. Held from the window at the playhead, for two seconds to start with |
| Picture | Speed that changes within a node | Not started |
| Sound | The sound of MP4, QuickTime, WAV, AIFF and MP3 media mixed to two channels at the sequence's rate, with gain per node | Built for export (`cutcraft-render`); a file's sound is decoded whole into memory, two hours at most |
| Sound | Roles for sorting and exporting stems | Free-text label only |
| Sound | How loud a sequence is, heard whole | Done (`craft-audio-dsp`, ITU-R BS.1770): loudness in LUFS, highest true peak and range, from the window's "Loudness" button, `cutcraft-cli loudness` and the agent entry point. Measured only; nothing is brought to a target loudness |
| Sound | Meters of what is being heard, left and right | Done in the window, as peak level while playing |
| Sound | Levels that change over time | Done: a node keeps levels at moments of it and moves evenly between them, in decibels; they survive cuts, trims and speed changes. Set from the inspector at the playhead, and shown as a line across the node in the timeline, which cannot be dragged. FCPXML does not keep them |
| Sound | A node's sound set to a side, and its low or high end cut away | Done (`craft-audio-dsp`): in the mix, movies and sound files, from the inspector and as an edit. Kept by OpenTimelineIO, not by FCPXML. Checked by how loud a tone comes out, not by ear |
| Sound | More or less of a node's low, middle and high sound, and its loud parts evened out | Done (`craft-audio-dsp`): three bands at fixed places, up to 18 dB either way, and one amount for evening out, which pulls down and never raises. Checked on a steady tone only; nobody has listened to it. Kept by OpenTimelineIO only |
| Sound | Other effects: bands at chosen places, reverberation, noise removal | Not started |
| Exchange | FCPXML 1.9–1.11 and OpenTimelineIO, read and written, with a note for everything not carried | Built |
| Exchange | XMEML timeline documents (`.xml`), read and written | Done (`craft-timeline`): what plays when, with a note for the node settings it has no place for |
| Exchange | Captions | Done as words at times of a sequence (`craft-captions`): read from and written to SubRip, WebVTT and the other caption files that library knows, set whole as one edit, shown under the preview, and drawn into the picture when asked, in one fixed look low in the frame. Not edited one by one in the window, not moved when the spine changes, plain text only (a file's styling and placing is dropped), one language, and not carried inside a movie or a timeline document, which says so |
| Exchange | CMX 3600 edit decision lists | Written and read. Written: the spine's media as cuts from one hour, with speed, direction and held frames as motion lines, markers as locators, and a note for all that is left out. Read: pictures as the spine and sound alone under it, with motion lines and locators; the frame rate is guessed from the timecodes, source times are taken as times into the media, transitions come in as cuts and events that play over others are left out, each with a note |
| Exchange | AAF | Not started (`craft-aaf`) |
| Output | A sequence written as an MP4 file, H.264 picture and AAC sound, from the window (in the background) and the command line | Built, at three qualities and at the sequence's size or narrower, for all of the sequence or a part: the stretch marked in the window, or the times given on the command line. One container and one pair of codecs |
| Output | One frame of a sequence as a PNG file | Done from the window (the frame at the playhead, at the sequence's size), the command line and for an agent |
| Output | The sound alone as a WAV file | Done: two channels of 24-bit samples at the sequence's rate, all of the sequence or a part, by naming a file that ends in `.wav` in the window, the command line or the agent's tool. Read back in trials, not listened to |
| Output | Other codecs and containers | Not started |
| Interface | Shelf, node settings, sequence view, status line | Built, plain. A node in the sequence view shows a small picture of where its media starts and the shape of its sound, read from the file in the background; not a strip of pictures along it, and nothing yet for a sequence used as media |
| Library | Pointing media at another file (one that was moved, or a better copy) | Done, one piece of media at a time: from the shelf, the command line (`relink`) or the agent entry point. Refused when the file is shorter than what plays of the media or lacks its picture or sound. Media with no file says so on the shelf. No search of a folder for many at once, and files that have gone are not marked until they fail to play |
| Interface | Skimming: the preview shows the moment under the pointer over the sequence view | Done, picture only, when switched on beside the zoom |
| Interface | Keyboard commands | Built, fixed keys: Space plays, arrows step a frame (Shift: ten) or jump between cuts, Home and End, Delete removes (Shift: leaves a gap), I and O mark a stretch and U unmarks, comma and full stop slide the chosen node, M marks, ⌘B cuts, ⌘Z and ⇧⌘Z undo and redo, ⌘S saves. Not yet through the Craft command registry, so they cannot be changed |
| Interface | Choosing files in the system's file chooser, and dropping files on the window | Done for opening media and libraries, and for where the library, a timeline document, a movie or a still is written; a name typed without an ending gets the ending of its kind. The choosers are tried in trials with answers given to them, not yet on a screen |
| Interface | Menus, docking | Not started |
| Interface | Translation, screen-reader names for the sequence view | Not started |
| Automation | Every edit as JSON from the command line | Built |
| Automation | MCP entry point confined to read and write roots | Built: `cutcraft-cli mcp` serves fourteen tools over standard input and output: make and read libraries, add, sort and group media, add sequences, every edit, a frame as a picture, movies and timeline documents. It works on library files, not on an open window. Tried by hand with a few requests, and by its trial; not yet with an agent |
