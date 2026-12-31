# Starship Phoenix remake 2.0.0: what is changed in this program

This is a changed version of RAC-RS 3 v0.6.4 by AsobiCodes (https://github.com/AsobiCodes/rac-rs3).
Changed by T00Sp00kyFoU, December 2026, with the help of Claude (Anthropic) and GPT Astra (OpenAI).
Licence as before: GNU General Public License, version 3 or later (file LICENSE).

The new look is switched on by the file `data/phoenix/remake.txt` and counts on the Phoenix's own map only (map 3); every other planet is drawn as before. A few small changes count everywhere, also without that file. They have a section of their own below. All changed places in the program carry the mark `[REMAKE]` or go through `remake::`.

## New files
- `rac-rs/src/engine/remake.rs`: reads `data/phoenix/remake.txt` and says what counts on which map. One line that it does not know, and the whole file is not used.
- `parts/p4/speed/stage42/host26_40/src/remake.rs`: changes the light programs of the Phoenix in memory, step by step from the list `data/phoenix/light.txt`. A step that does not fit leaves the original program as it is, with a line in the log.

## Changed files, for the Phoenix's own map
- `rac-rs/src/rac3/install_start.rs`: finds the remake's folder at a normal start. When files of the remake are missing or cut off it says so and does not start; it compares names and sizes with the list `data/phoenix/files.txt`. Take that list away when you change the data yourself. `rac3/host.rs`: tells the engine which map is being drawn.
- `rac-rs/src/engine/lib.rs`, `parts/p4/speed/stage42/host26_40/src/{lib,programs}.rs`, `studio/winner/startup.rs`: the two new files are called here.
- `rac-rs/src/engine/viewer/studio/casting.rs`, `studio/detail.rs`: the remade moving bodies (doors, vendor, lifts and so on) come from `data/phoenix/figures` and `data/phoenix/detail`.
- `rac-rs/src/engine/viewer/{lamp_shine,retail_glow}.rs`: the glow of an old lamp stays off where a new lamp hangs, because the new one glows by its material.
- `rac-rs/src/rac3/{moby_dbg,scene}.rs`: old moving bodies that a new part stands in for are not drawn. `rac3/tie_gloss.rs`: the same for painted reflections.
- `rac-rs/src/rac3/options.rs`: the remade rooms exist in the Enhanced light only. On this map it stays on when the option Lighting is set to Classic, because Classic would show the old pieces, and nothing where a new room lies.
- `rac-rs/src/rac3/own_places.rs`: the ship seen from outside, in the film before the landing, stays the disc's own.
- `rac-rs/src/rac3/crater_coll.rs`: with the new room selected, the walkable cargo bay lies in the memory of the crater collision. On this map there are no craters; everywhere else they work as before, and the memory is cleared on the way.
- `rac-rs/src/rac3/veg.rs`: the port keeps its own copy of the disc's walls, for the camera and for the solid scenery. With the bay selected, its floors and walls are put into it from `data/phoenix/ground.txt`. Without this the camera stays behind the old wall when the player comes out of the new door.

## Changed files that count everywhere
- `rac-rs/src/engine/viewer/studio/winner/page_pics.rs`: when two folders hold a picture of the same name, the folder that comes last counts (before, the folder's name decided).
- `rac-rs/src/engine/viewer/studio/winner.rs`: when the remake's parts cannot be used, the game says so and ends. Without them the ship would have holes. On the Phoenix's map it also keeps 900 MB more free when it chooses the size of the pictures, which only matters for cards with 8 GB or less.
- `rac-rs/vendor/wgpu-core` (switched on in `exe_rc3_all/Cargo.toml`): a copy of the library wgpu-core 30.0.1 with one small change, shown in `changes/wgpu-core-30.0.1.patch` of the project and explained in its `README_RAC_RS.txt`. The source package holds the whole copy. If you start from the patches instead, put the published wgpu-core 30.0.1 (from crates.io) into that folder first and apply the small patch there. A picture that draws with a ray tracing list now holds the geometry in that list until the card is done with it. Before, a picture drawn with an unchanged list held the list only, so geometry that the next list replaced was freed while the card could still be reading it. The graphics driver then resets and the game ends with "the graphics device was lost". The Phoenix's own model is large enough to show it (147 MB, a block of its own), and so are other large maps. `RAC_TUNE=,room_churn=40` replaces the model all the time, for tests; the log then says how many pictures had used the old list. **This one may be worth taking over into RAC-RS 3 itself.**
- `rac-rs/src/engine/viewer/studio/trace/{moved,chunks}.rs`, `rac-rs/src/engine/vram.rs`: a new model of the ray tracing scene is only made when the card has the memory for it. The helper thread waits up to 20 seconds for it; if it is still missing, or an allocation fails, the model from before stays. Before, an upload that found no memory made wgpu give up the whole card, and the game ended.
- `rac-rs/src/rac3/game.rs`: this copy starts without the launcher, so the game itself says when the disc image is missing.
- `rac-rs/src/rac3/build_info.rs`, `rac3/lib.rs`: the window title and the log say that this is a changed program.

## The picture pack
`data/phoenix/pages/03/pages/pages.pack` is not exactly what `rac3-play.exe --page-packs` makes. Our pictures use the roughness as a code: up to .06 is a lamp, about .5 is bare metal, above that is paint. The port makes the smaller picture sizes rougher where bumps vanish, so at a distance lamps would turn dark and metal into paint. In this pack the smaller sizes keep the code of their full size.

How it is built: see BUILD.txt. The installer's source is in the folder `phoenix-setup/source` and is built with the same tools (`cargo build --release`).
`packer TREE ORIGINALS OUT --version TEXT --settings phoenix-setup/settings.json --existing EXISTING_TREE` makes `phoenix.pack`: files that build on a file of the game go in as a difference only, everything else must be our own work.


## Changes for 2.0.0

The ship uses the colours of the 2004 game. The lamps in each room still
light the ship. The new light table keeps the moving body tag read in
fade_sun independent of the material pages.

In rac-rs/src/engine/viewer/studio/winner, crowd.rs and policy.rs keep
the original moving pictures for parts that still use them. The new ship
parts use their own materials. In the same folder packet.rs and
page_relief.rs raise the limit for relief maps on this ship to 128.

The game title and both ship mods show 2.0.0. The base game remains
RAC-RS 3 v0.6.4. Setup now suggests a separate folder and shortcut for
version 2. Its settings are in phoenix-setup/settings.json.

## Room selection

Pass the full tree first and the existing rooms tree last. Setup and packer
use PHXPK002. A shared entry has a null rooms field. Other entries belong
to all or existing. Setup checks both sets of paths before selecting one.
The same player runs both. The existing rooms copy has no ground file,
room script or override for crater collision. In rac3/states.rs the player
refuses quick saves that need the missing floor, before resuming the game.
