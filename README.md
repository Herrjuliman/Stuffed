<img src="assets/icon.png" width="96" alt="">

# Stuffed

**Your disk is stuffed. Here's why.**

A small disk cleaner for Windows, written in Rust. It scans a drive, explains in
plain English what is taking the space, and lets you delete the junk with one button.

![Stuffed showing a list of junk that is safe to clean](docs/screenshot.png)

## What it does

- **Clean up** lists junk that apps make again by themselves: old temporary files,
  browser caches, crash reports and more. Untick what you want to keep, then delete.
- **What's using space** shows every folder by size, with a short explanation and a
  label: safe to clean, be careful, yours, or leave alone.
- **Biggest files** lists every file of 20 MB or more, with search. You can delete your
  own from here.

After you delete something, everything updates by itself.

## How it keeps your files safe

- Nothing is deleted until you pick it and confirm.
- You choose between the Recycle Bin and deleting forever. Deleting forever can't be
  undone, so Stuffed asks once more. If something is too big for the bin, Windows asks
  you first.
- Junk is only ever deleted from a [fixed list of folders](src/rules.rs). Your own
  files are never ticked for you.
- Every item is checked again right before it is deleted. If it changed, contains a
  link to somewhere else, or belongs to a browser or app on the list that is running,
  it stays.
- If an app has to be closed first, Stuffed tells you which one after the scan. Close it
  yourself, or let Stuffed do it. It asks twice before it closes anything.
- Temporary files stay until nothing has touched them for a week.
- Windows, installed programs, synced folders such as OneDrive, mailboxes, password
  vaults and virtual disks can't be deleted from Stuffed.

Deleting forever frees the space right away. Otherwise it is freed when you empty the
Recycle Bin.

## Light on your PC

Stuffed is one file of under 5 MB. It installs nothing and saves no settings.
It scans with low priority on at most half your processor cores, and nothing runs
after you close it. It has no network code. It doesn't need to run as administrator,
so please don't.

## Good to know

- Windows keeps some folders closed to apps. Stuffed tells you how many it could not see.
- The Windows folder looks bigger than it is, because many files in it share space.

## Get it

Download `stuffed.exe` from
[Releases](https://github.com/Herrjuliman/stuffed/releases/latest) and open it. You need Windows 10 or 11, 64-bit.

The file isn't signed yet, so Windows may warn you the first time. You can compare it
with the checksum next to it, or build it yourself:

```
cargo build --release
```

See what is new in the [changelog](CHANGELOG.md).

## Help out

Know a cache that Stuffed is missing? Add it to `src/rules.rs` and run `cargo test`.
The tests refuse rules that reach too far.

MIT license.
