# Starship Phoenix Remake

A free fan remake of the Starship Phoenix from *Ratchet & Clank: Up Your Arsenal*, for [RAC-RS 3](https://github.com/AsobiCodes/rac-rs3), the PC port by AsobiCodes.

![The main hall, 2004 and version 2](pictures/hall.jpg)

The whole ship is rebuilt: main hall, bridge, crew quarters, lounge, shops, tank deck and generator room. New models, new light, new materials. The way through the ship is the same as in 2004. If you like, you also get a new cargo bay you can walk into.

**[Download the latest version](https://github.com/xxxg0dzragexxx/starship-phoenix-remake/releases/latest)**

## New in version 2

- **The colors of 2004.** Version 1 made the ship bluer than it was. Floors, walls and doors now follow the original textures.
- **New light.** It was calculated again for the new colors. It comes from the lamps on the ship and from what bounces off the rooms.
- **You choose the rooms.** Leave **Add the new cargo bay** ticked for the whole remake, or clear it to remake only the rooms from 2004. You can change your mind later.
- **Repaired:** on a desktop RTX 5070 Ti and on some RTX cards with 6 GB, version 1 could stop drawing the ship. If you have one of these, please update. Two pictures were also missing on the lounge screen, and the orange shop box ignored the ship's lamps.

## What you need

- Windows 10 or 11, 64 bit
- RAC-RS 3 **version 0.6.4** with all packs, installed with the RAC-RS Launcher from your own **European disc** (SCES-52456). Keep your disc image where it is
- A graphics card with ray tracing, as RAC-RS 3 asks for, best with 8 GB of its own memory or more. Made and tested on an RTX 5080 with 16 GB; no other card has been tested yet. Smaller cards were only simulated: 8 GB with the Medium preset and 6 GB with Low showed the same picture as without a limit
- 32 GB of memory
- Free space on the drive where the game is installed: about 3.2 GB. Setup shows the number for your PC

## Install

1. Close the game and the launcher.
2. Unpack the whole zip into a folder of its own, not into the game. `Setup.exe` and `phoenix.pack` belong together. Keep both for updates and repairs; to remove the copy, `Setup.exe` alone is enough.
3. Start `Setup.exe`, choose whether you want the new cargo bay, and press **Install**.
4. Play with the new icon "Starship Phoenix 2". The first start takes longer, because the light is prepared for your graphics card.

Your normal game is not changed. Setup makes a second copy beside it, with its own saves, that shares the big game files. That is why you should not change or overwrite files in the `data` folder, or big files of a mod, in either one: the change would show up in both. Windows may say that it does not know the publisher, because the program is not signed. "More info" and "Run anyway" opens it. To remove the remake, start `Setup.exe` again. Your saves and files you added to the copy are kept.

**You already have version 1?** Version 2 goes into a folder of its own, so you can keep both and compare. If you would rather update the old copy, select its folder in Setup and press **Update**. Your saves and settings stay, and quick saves made in version 1 still load.

**With or without the cargo bay, later:** start `Setup.exe`, select your Phoenix copy, set the tick box and press **Update**. Save normally in the game before you do. A quick save (F5) remembers the rooms it was made with; if the game does not accept one after the change, load a normal save.

The Phoenix is the third stop of the story, after Veldin and Florana. To go there right away: PC Options, Cheats, Debug mode. Press PageUp on Veldin, wait until you have landed, then press it again. Once Debug mode was on, there are no achievements until you restart the game.

## Pictures

| | |
|---|---|
| ![Bridge](pictures/bridge.jpg) | ![Tank deck](pictures/deck.jpg) |
| ![Lounge](pictures/lounge.jpg) | ![The new cargo bay](pictures/cargo.jpg) |

## Good to know

- Only the Phoenix is remade. All other planets look the way RAC-RS 3 shows them.
- The new rooms exist in the "Enhanced" light only. With "Classic" under Lighting in PC Options, the Phoenix still keeps the Enhanced light.
- Later in the story the Phoenix is attacked. That mission uses a second map of the ship, which still has the look of RAC-RS 3.
- Normal saves work in both games. Keep quick saves (F5) with the game you made them in.
- The launcher updates your normal game, not the copy. The copy stays on 0.6.4. Setup only works with 0.6.4 as well, so for a newer RAC-RS 3 look for a newer remake here.
- It was tested on one PC so far. If something looks wrong, please open an issue with a picture and the name of your graphics card.

## What is inside, and what is not

The download holds only our own work: models, pictures, light and the changed program. It holds no part of the game and no pack of the port. What our work builds on is taken from your own installed game, on your own PC.

The programs are free software under the GNU GPL 3.0 or later. Their complete source code is in `Starship-Phoenix-Remake-2.0.0-source.zip`, beside every download. The models, pictures and light data may be shared for free, unchanged. They may not be sold. AsobiCodes may also change them and build them into RAC-RS 3 and its installer, as long as that stays free.

## For developers

- `changes/`: everything we changed in RAC-RS 3 v0.6.4, as one patch (34 files, `git apply`), a second small one for the graphics library wgpu-core, and an explanation of what each change does. The new look belongs to the Phoenix's own map and comes from the remake's files; a few small changes count everywhere and are listed there.
- `phoenix/`: the list of light changes, the list of placements, the cargo bay's floors and walls, and the mod that makes them walkable, as plain text.
- `installer/`: the source of Setup. It builds the remake from differences to the player's own files and never writes into the original game.

## Thanks

*Ratchet & Clank* belongs to Sony Interactive Entertainment and Insomniac Games, who made it. This is a fan project. It is not affiliated with or endorsed by them.

RAC-RS 3 by [AsobiCodes](https://github.com/AsobiCodes): without this port there would be nothing to build on.

Remake: T00Sp00kyFoU. Built with the help of Claude (Anthropic) and GPT Astra (OpenAI). Some pictures were made with MiniMax H3.
