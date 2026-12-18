# Download Sources

RecompDeck can download a game's files from lists the player supplies, install them in the
Library, and match them to a recomp so it sets itself up. The launcher ships no source and no
game file: every list is the player's own, kept in the launcher's data folder, never in this
repository.

## The List Format

A source is a JSON file (a link to one, or a file on this PC) in Hydra's shape:

```json
[
  {
    "name": "Example Game",
    "downloads": [
      {
        "title": "Example Game (v1.0)",
        "fileSize": "1.2 GB",
        "uploadDate": "2026-01-02T03:04:05.000Z",
        "uris": ["https://example.com/file.zip", "https://example.org/mirror.zip"]
      }
    ]
  }
]
```

- Each game can have several downloads (copies of it), and each download several links.
- The size and upload date in the list are display values: the size is rounded, and the launcher
  uses a known size over an unknown one and a newer upload date over an older one when it ranks
  copies (see [Copy Ranking and the Recommended Copy](#copy-ranking-and-the-recommended-copy)).

## Adding and Managing Sources

Settings → Download sources:

- add a list by its link, import a local JSON file, or import a saved list of sources;
- each source has its own name, colour, on/off switch and place in the list;
- its games show in the Catalog with its badge;
- its games browser searches and sorts what it holds, and checks each game's links (see
  [Checking Links](#checking-links));
- Export writes the list of source links to a folder you pick.

The core ranks a game's copies and marks one of them Recommended. You can also pick a copy
yourself; a copy you pick explicitly is always tried first (see
[Copy Ranking and the Recommended Copy](#copy-ranking-and-the-recommended-copy)).

## Source Kinds

Each source has a kind: what its games are. The launcher labels eight kinds, and a source has
one of them — or none until it's told.

| Kind | Label |
|---|---|
| `repack` | Repack |
| `preinstalled` | Pre-installed |
| `scene` | Scene Release |
| `drm-free` | DRM-Free |
| `rom` | ROM / Emulation |
| `mods` | Mods & Updates |
| `catalog` | Catalog Only |
| `mixed` | Mixed |

The kind a source shows is the one you chose, if you chose one; else the one its own list
declares; else none.

**Detection.** When a source is added by link or file, refreshed, or a list is pasted in, the
launcher reads the list's own JSON for a kind it plainly declares: a top-level `type`, `kind`,
`category`, `format` or `contentType` field, or a plainly-named boolean (`"repack": true`). The
word is matched case, dash, space and underscore-insensitively against a closed vocabulary:
repack; pre-install / pre-installed / preinstalled; scene; drm-free / drm free / no-drm /
drmfree; rom / roms / emulation / emulators; mod / mods / update / updates / dlc / dlcs;
catalog / metadata / info / info-only; mixed. Anything outside those words is left unclassified:
the launcher never guesses a kind a list didn't declare, and a list with no declaration stays
kind-less until you say what it is. Detection reads the fetched list itself, never a cached
copy of its games.

**Manual override.** The kind you set in Settings → Download sources always wins over the
detected one, and detection never writes over your choice. Clearing your choice falls the
source back to whatever its list declares.

**Persistence.** A kind — detected or chosen — is saved in the launcher's own settings, next to
the source's name, colour and place; it is never written into the source's JSON. It survives
saving and syncing settings, and it goes away with the source when you remove it.

**Export caveat.** Export writes the source links only, and import reads links only: kinds are
not carried between machines. On a new machine, each imported source picks its declared kind
back when its list is fetched or refreshed; a kind you chose by hand you choose again.

## Groups

Links are grouped before anything is tried:

- A group is one site: a direct link is a group on its own, and the parts of one copy on the
  same site are one group, downloaded together.
- Magnets are grouped by infohash, so two spellings of the same torrent are one copy and are
  tried once.
- A group that fails is the unit of fallback: the next group is tried only after the failed
  group's files have been cleared away (see [Fallback and Clean-Up](#fallback-and-clean-up)).

## Copy Ranking and the Recommended Copy

The core (not the window) ranks a game's copies and marks one Recommended, shown in the
source's Versions view. The UI follows the core's recommendation. Ranking is by these criteria,
in order:

1. **How the copy can be resolved:** copies readable without a debrid service first, then
   debrid-only copies supported by the configured service, then copies that need a debrid
   service when none is configured.
2. **Number of distinct sites** the copy is on.
3. **Known size before unknown size.**
4. **Upload date**, newest first, as a minor tie-break.
5. **Original order** in the list.

A copy you choose yourself always comes first in the core's tries, ahead of the recommendation.

## Fallback and Clean-Up

Copies are tried group by group. If a group fails:

- every file it downloaded and already placed is removed before the next group starts, so two
  copies are never mixed in the game folder;
- the next group is then tried, until one copy completes or no group is left.

Size is checked only when it is known reliably — a single link making a single file. The
tolerance is ±5%, with a minimum allowance of 2 MiB, because the sizes in a list are rounded
display sizes. The final failure message says how many copies were actually tried.

## How Links Are Resolved

- Some known sites are read directly by the launcher. For a known site that lists several files,
  or a folder, every file in the listing or folder is downloaded — not only the first one.
- Any other direct link is tried as it is, as a direct file link.
- A site that can only be read through a debrid service is unlocked when a service is configured
  (see [Debrid](#debrid)).

## Checking Links

The link check in a source's games browser resolves links with the configured debrid service,
if there is one. Its verdicts are deliberately narrow:

- Only a confirmed 404 or 410, or an explicit "gone" from a service, is **Gone**.
- A transient failure — a network error, a 429, or a 5xx response — is **Unknown**, never Gone.
  A momentary problem does not write a copy off.
- When a HEAD request is refused, the check falls back to a bounded GET request.

The link check never starts a torrent wait: a magnet stays **Unknown** there (see
[Torrents](#torrents)).

## Debrid

A debrid service is optional. It unlocks the sites only a service can read, and magnets (see
[Torrents](#torrents)). Its key is stored in the system's credential store when one is
available — on Windows, in Credential Manager, in slots separate for the account, the proxy and
the debrid key, so clearing the debrid key clears only that key. The key is never in the
settings file, a log or an error message.

Real-Debrid can also be signed in with its OAuth2 device flow. The refresh token from that
flow is kept, but automatic renewal is not implemented: when the token expires, sign in again
to authorize it afresh.

## Torrents

A magnet link goes through the configured debrid service:

1. the magnet is added to the service;
2. the launcher waits for the service to finish downloading it (the wait can be cancelled, and
   it is bounded);
3. files are selected at the service if needed;
4. the resulting files are downloaded.

With no debrid service configured, a magnet fails with a clear error. There is no false success.

A link to a `.torrent` file is not accepted: the launcher needs the magnet link. If a list
gives you a `.torrent` file link, use the magnet link for the same torrent in that entry
instead — your torrent client can show the magnet link for a torrent it has.

## Source Cache

Fetched lists are cached in the launcher's data folder:

- a cached list is fresh for 6 hours;
- on a network error, the existing cache is used as a fallback;
- an empty list from a remote source never replaces a good cache;
- cache writes are atomic, so an interrupted write does not leave a half-written list.

## The Availability Note on a Recomp's Page

When one of the player's sources holds a game whose title matches a recomp's original game, the
recomp's page says so above its buttons: the copy that was found, and a Download button that
opens the copies the player can choose from. Nothing is downloaded from that note by itself: the
player picks a copy, and the download starts as usual.

The note is asked for once per recomp and kept until the sources change. A lookup that found
nothing is asked again on a later redraw, so a source added afterwards shows up without a restart.

## Matching a Downloaded Game to a Recomp

Before downloading an original game, the launcher can suggest a source title when it resembles
a recomp's name, original game name, an alias, or other available name metadata. It ranks the
choices; it never treats a name alone as proof. Only a strong name match is offered for an
original game to download; prose such as an Easy Setup label is not a game title and is never
used as one. The player chooses a source title explicitly, or chooses no source title and uses
a recomp's manual setup.

Once a downloaded game is installed, the launcher checks its files against each recomp's
manifest and offers what matches, in three levels:

- **Verified**: a known dump (size and CRC32) or the manifest's own check matched.
- **Metadata**: the name looks alike, but nothing checked the files: you confirm.
- **Manual**: the recomp declares nothing to check by: its files are picked by hand in its
  Easy Setup page.

Nothing is matched silently. Choosing a recomp fills its input with your file and runs its
setup, including its prepare step (shown before you agree). A recomp without checksums is
never dropped: it stays available for manual setup.

## Steam, Epic and GOG (optional)

Settings → Download sources has a "Game accounts (optional)" card under the sources. Everything
in it is optional and off until the player fills it in; the classic sources above it work exactly
as before with nothing set here.

- **Steam** connects with the player's own Steam Web API key and SteamID64, never with a Steam
  password — the launcher has no field for one. The key is the player's to create at
  <https://steamcommunity.com/dev/apikey> (signed in to Steam there); the SteamID64 is the
  numeric id on a Steam profile. With those saved, the card lists the games the Steam Web API
  reports as owned, most-played first, with a local text filter. Play and Install open the game
  in the player's own Steam client (`steam://run/<appid>` / `steam://install/<appid>`); trailers
  come from the game's Steam store page; the achievements view shows how many of the game's
  achievements are unlocked out of the total, from the same Web API. There are no Steam cloud
  saves through the public API: the launcher's saves stay the recomp installs' own saves.
- **Epic Games Store** and **GOG** are store links only. The player connects in the store and
  downloads in that store's own launcher; this launcher collects no identifier, password or
  session token for either store, and makes no direct connection to them.

## What the Launcher Never Does

- It never ships, hosts or commits a source list or a game file.
- It never fetches a source the player didn't add.
- It never reports an unavailable download as done: a link that fails says why, and the next
  site is tried.
