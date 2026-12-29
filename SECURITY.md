# Security policy

## Supported versions

Only the latest version of the crate gets security fixes. Please check that the problem still exists in that version before you report it.

## Reporting a vulnerability

Please do not open a public issue. Use the [private report form](https://github.com/dragonofmercy/egui-cleartype/security/advisories/new) instead (a GitHub account is required). Only the maintainer can read the report until it is published.

Include the versions of egui-cleartype, egui and Windows, what an attacker could do, and a small program, text or font that reproduces the problem. Remove personal data first.

The crate is maintained by one person in their spare time, so there is no guaranteed response time. Once a fix is released, the report is published as a security advisory, with credit to you if you want it.

## Scope

The crate calls DirectWrite and OpenGL through `unsafe` code, and draws with wgpu in apps that use it. These are examples of problems to report privately:

- a text or a font that makes the crate read or write memory out of bounds
- undefined behavior that an app can cause with the safe functions of the crate

Text that is drawn wrong, or a crash without any other effect, can go in a normal [issue](https://github.com/dragonofmercy/egui-cleartype/issues).

A vulnerability in egui, DirectWrite or a graphics driver should be reported to its own project. Report it here too if the way the crate uses it is the cause.
