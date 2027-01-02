# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Once there is a release to generate notes from, this file is produced from
[Conventional Commits](https://www.conventionalcommits.org/) via [git-cliff](https://git-cliff.org/).
Until then it is written by hand.

## [Unreleased]

**Nothing has been released.** Everything below is on `main` and has to be built from source.

### Added

- A transparent, always-on-top overlay that stays out of the way of the desktop underneath, with
  per-region click-through.
- Multi-monitor support including mixed DPI, portrait displays and negative coordinates.
- A global summon hotkey, `Win+Shift+U`, with conflict handling.
- Starting the app opens the overlay ready to place an area. Before this, only a development build
  did that, and an installed build started hidden with just a tray icon.
- A first-run tour, taught on the overlay itself rather than in a separate window. Four steps: draw
  an area, give one a type, hand the screen back and take it again, and a sheet of every shortcut.
  Each of the first three moves on when you do the thing it describes. It runs until you finish or
  skip it, and a settings file under `%APPDATA%\VyLone\UP-TAKE` remembers that you did.
- While *Show UP-TAKE in screen recordings* is on, the tray icon is red and says so when the
  pointer rests on it.
- A whole screen grab, `Win+Shift+G`, copying the monitor under the cursor to the clipboard without
  summoning the overlay. It goes through the same capture call the freeze uses when its fast path is
  off, so expect the same lateness.
- System tray icon and menu, and a single-instance guard.
- While *Show UP-TAKE in screen recordings* is on, the settings window and the frame around each
  monitor are red instead of blue. The areas keep their colours.
- *Reset* in the settings asks before it puts every setting back.
- Areas: drag to create, then move, resize and dismiss them. Areas live until dismissed or until the
  app exits, and do not survive a restart.
- Six area types, chosen in the area's own settings, which a right-click opens beside it
  (Ctrl+right-click opens the area's menu instead). A plain pinned region; a screenshot
  area that captures what is under it and keeps the still, which Copy and Save export; a filter
  area that tints what is underneath and lets clicks pass through to it; an upscale area that
  sharpens the piece of screen under it in place, without magnifying it, as a still rather than a
  live view; an OCR area that reads the text under it, shows what it read in place, and puts
  that text on the clipboard so it can be pasted straight into something else; and a watch area
  that shows a notification card when the screen under it starts changing, or stops, or, placed
  over a progress bar, when the bar is full, and at any percentages you set on the way; set to
  look for a colour, when that colour appears; or, set to a snapshot of what it shows, when that
  snapshot appears anywhere inside it, or, with *Ignore the background* on (off by default), when
  what stands out in the snapshot does, on any background it still stands out from. The snapshot
  can also be a PNG or JPEG file, found at exactly its own size. With *Allow small differences* on
  (off by default, turned on when a JPEG is chosen) the snapshot is also found when compression or
  noise has changed its pixels a little. When a snapshot would still match
  without its main part, the area's settings say so and advise drawing the area closer.
  Taking a snapshot, with *Take a new snapshot* or by
  choosing the snapshot setting, flashes the area and, with the area's notifications on, shows a card
  saying the snapshot was taken. *Notifications* in its settings switches all of an area's cards off. A watch
  area starts watching the moment it is made, and `P` or *Pause* in its settings pauses and resumes it. The
  installer carries the OCR runtime and the models; they are not in this repository, and three
  checksummed scripts fetch them before a build can bundle them. (This said "two" scripts until
  2026-09-08; there are three, one each for the runtime, the detector and the recogniser.)
- Sticky areas. Any area can be told in its settings to follow the window under it. It moves with
  that window. When the window is resized the area scales with it, and its settings offer three other
  answers: scale only its position, keep its distance from the nearest corner, or keep its distance
  from the top left corner. While the window is minimised or closed the area is hidden. It is still
  there when you place areas, dimmed and marked "Paused", so you can free it, move it or remove it.
  When a window of the same program with the same title appears, the area joins it. Content that
  scrolls inside the window is not followed.
- Freeze the screen while placing an area, with `Ctrl+Space`.
- The overlay is excluded from screen capture by default, so other recording tools do not see it
  unless *Show UP-TAKE in screen recordings* is turned on.

<!-- source: STATUS.md Phase 1 (1A merged, 1B partial, 1D partial); ROADMAP.md tasks 1.1 to 1.9f,
     plus 1.34 and ADR-0044 decisions 1 and 3 (the entry about starting the app),
     1.47 and ADR-0049 decision 3 (the sticky entry, written on the branch that built it),
     1.23 (Filter), 1.24 and 1.29 (Upscale; 1.29 and ADR-0031 are what make the entry say
     "sharpens" rather than "magnified", reversing 1.24 on the founder's verdict), 1.26 and 1.31
     (the OCR area and the pipeline behind it; ADR-0035 and BACKLOG.md I-337 are the source of
     the sentence about where the runtime and the models live. That sentence said "not packaged
     yet" until the branch doing I-337's packaging work rewrote it; this comment went on quoting
     the removed wording for the length of one review round. ⚠️ It then said I-337 "landed on
     2026-09-02" as accomplished fact while the row was open and the branch unmerged, which is
     the same overclaim the README comment had to be corrected for one round earlier, in the
     same twin-document shape. I-337 closes on the merge, not before), 1.13 (the clipboard half
     of that entry: the recognised text is copied automatically, which is the whole of what 1.13
     is. It reached this line on the branch that built it rather than a session later, which is
     the correction the two notes above record being needed twice), 1.27 (area types chosen from the area's own menu) and
     1.28 (those types in a submenu), which the "Six area types" entry above derives from and
     which sit outside the 1.1-1.9f range this line used to name on its own. `P-6` asks for the
     source of the claim rather than of the page, and that range stopped covering the entry when
     the entry was rewritten. Corrected after the independent review of 1.28.
     This quoted the entry as "Three area types" until 2026-08-22, three lines below the line that
     had just been corrected to four, and named neither 1.23 nor 1.24 as a source for types the
     entry describes. The control in `src/lib/built-type-count.test.ts` now reads this sentence too.
     The previous entry read "Project scaffolding: license, community files, CI groundwork" and had
     not been touched since Phase 0. -->

