# Changelog

## 0.7.1 (2027-01-02)

* Fixed missing values in other extensions' columns for files that are not local.
* Updated to nautilus-extension3 0.9.2 (crate was renamed from nautilus-extension).

## 0.7.0 (2026-12-28)

* Show an error instead of crashing when only non-local files are selected.
* Show an error when tmsu is missing or fails, instead of crashing or ignoring the failure.
* Fixed crash when viewing or changing the tags of the filesystem root.
* Fixed crash when the same TMSU menu item is used twice.
* Fixed crashes and wrong tags caused by unusual characters in tags or file names.
* Fixed removing tags that start with a dash.
* Fixed the tags list showing several tags as one after an edit.
* Fixed the tags list jumping to the top when a tag is opened for editing.
* Fixed Nautilus freezing while tags load in the TMSU tags column, the Properties page and the "Edit tags" window, and limited each lookup to 15 seconds.
* Fixed a rare freeze when changing tags while a network folder does not respond.
* Load tags for several folders at the same time, so a slow folder no longer delays the TMSU tags column in other windows.
* Ignore relative and empty PATH entries when looking for tmsu.
* Updated nautilus-extension to 0.9.1.
* Updated gtk-rs dependencies to gtk 0.19 and glib 0.22.
* Require GTK+ 3.22, GLib 2.56 and Rust 1.92.
* Require glibc 2.34 for the released .deb and .so.

## 0.6.2 (2022-07-27)

* Fixed tags edit dialog invalidation bug causing temporary "unknown" text in TMSU tags column.

## 0.6.1 (2022-07-27)

* Updated nautilus-extension to 0.8.0.
* Fixed Clippy lint warnings.

## 0.6.0 (2022-07-26)

* Updated nautilus-extension to 0.7.0.
* Updated gtk-rs and related dependencies to 0.15.
* Require GTK+ 3.20 and Rust 1.57.

## 0.5.5 (2021-08-27)

* Automate GitHub release using GitHub Actions.

## 0.5.4 (2020-04-30)

* Updated nautilus-extension to 0.5.0.
* Updated gtk-rs dependencies.

## 0.5.3 (2019-04-18)

* Updated nautilus-extension to 0.4.0.

## 0.5.2 (2019-02-10)

* Fixed Debian .deb package dependencies.

## 0.5.1 (2019-02-10)

* Updated dependencies.
* Built with Rust 1.32 (not a strict requirement).

## 0.5.0 (2018-07-28)

* Fixed crash on Properties page when opening remote files.
* Require Rust 1.27.

## 0.4.2 (2018-04-03)

* Fixed crash on Properties page.

## 0.4.1 (2018-03-24)

* Handle filenames with colon (`:`).

## 0.4.0 (2018-02-19)

* Fixed compilation on Rust 1.24.
* Require GTK+ 3.18+.
* Updated gtk-rs dependencies for various fixes.

## 0.3.0 (2016-11-21)

* Added dialog to list, edit, and remove tags.
* Properties tab.
* Refactored code to remove almost all unsafe code.

## 0.2.1 (2016-09-17)

* Info provider: Use Mutex and fix Arc misuse that was possibly leading to segfault.

## 0.2.0 (2016-09-17)

* Ported to Rust. Previous [Python version](https://github.com/talklittle/tmsu-nautilus-python).

## 0.1.0 (2016-08-13)

* First source code release of TMSU Nautilus extension.
* Right-click on file to add tags.
* Display tags in file browser column.
