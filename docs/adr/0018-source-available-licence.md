# ADR 0018: Source-available licence (FSL-1.1-Apache-2.0)

Status: accepted

## Context

Glyphdex is being published. The workspace was `UNLICENSED`, so nobody could legally use or build it. The goals are that anyone can read, run, modify and self-host the app, and that a fork cannot be sold as a competing product while the project is young. The code has no outside contributors yet, so the copyright is held by one person and any licence can be chosen.

## Decision

License the code under the Functional Source License, version 1.1, Apache 2.0 future licence (FSL-1.1-Apache-2.0, published as FSL-1.1-ALv2 at fsl.software). The text in `LICENSE` is the official template with the licensor set to Andrea Scorti and the year 2026. Each version converts to Apache-2.0 on the second anniversary of its release.

The project is described as source-available, never as open source, because the FSL is not approved by the OSI.

Supporting changes:

- `Cargo.toml` uses `license-file = "LICENSE"` (the workspace and every crate inherit it), since cargo has no SPDX identifier for the FSL.
- `deny.toml` and the `licence-check` workflow run `cargo deny check licenses` on pull requests. Only permissive licences and MPL-2.0 are allowed, so no GPL, AGPL or SSPL dependency can enter.
- `THIRD_PARTY_NOTICES.md` is generated with `cargo about` (command in the file header) and ships in the app bundle and the DMG next to `LICENSE`. It points to the source of the two linked MPL-2.0 crates, nucleo-matcher and option-ext.
- The name Glyphdex and the logo are trademarks, stated in the README. Trademark terms are kept out of the licence. The FSL has its own short trademark clause that grants no trademark rights.

## Alternatives considered

**AGPL-3.0**

Pros:
- OSI approved open source.
- Network use triggers the source obligation.

Cons:
- Does not stop a competitor from selling a fork, it only forces them to publish it.
- Many companies ban AGPL code, which limits adoption.
- Hard to relicense later without a contributor agreement.

**PolyForm Noncommercial**

Pros:
- Simple and well known.

Cons:
- Forbids all commercial use, including internal use at a company, which is more than needed.
- Has no automatic conversion to an open licence.

**MIT, Apache-2.0 or MPL-2.0**

Pros:
- Maximum adoption and trust.
- OSI approved.

Cons:
- Anyone may resell a fork as a competing product from day one.
- Going back to a restrictive licence later is painful and unpopular.

**PolyForm Shield (fallback)**

Pros:
- Same intent as the FSL: allows everything except competing use.

Cons:
- Never converts to an open licence, so it is less friendly to users and contributors.
- Less widely recognised than the FSL.

It stays the fallback if the FSL turns out to be unsuitable.

## Consequences

- Users can read, build, run, modify and self-host Glyphdex, including inside a company. Offering a competing product or service is not allowed.
- Two years after each release that version becomes Apache-2.0, a public commitment that cannot be withdrawn.
- Glyphdex cannot use the label open source in the README, the site or release text.
- The licence gate blocks new dependencies under copyleft or unknown licences until the allowlist is changed on purpose.
- Contributions need a policy (CLA or DCO) before outside pull requests are accepted, because relicensing needs the right to do it. That is a separate step of the release plan.
- The two linked MPL-2.0 crates are used unmodified. Modifying them would require publishing those changes.
- Fonts, icons, the Excalidraw bundle and site content still need their own licence audit (step 3 of the release plan).
