---
name: vds4e-documentation
description: Write or update VDS4E documentation (root, device, adapter, example and hardware READMEs, guides, badges, navigation, screenshots, hero art) and check it for drift and unproven claims. Use after a product, interface or UI change, or when asked to update docs, refresh screenshots or check links.
---

# VDS4E: documentation maintenance

The obligations are in [CONTRIBUTING](../../../CONTRIBUTING.md#documentation-expectations). This skill adds the conventions and the drift check.

## Claims

- Verify every command, path, flag, endpoint and capability against source; run it when that needs no privileges.
- "Released" means contained in the latest release tag (`git ls-tree <tag>`, the Releases page). Mark anything else *on `main`*.
- Do not present an experimental or unconfirmed feature as usable (for example a registry until something is confirmed published there).
- Hardware status is stated per stage: concept, schematic, routed PCB, autorouted preview, physical verification. A render is labelled a render.
- English, precise, no hype, no emoji, no local machine paths.

## Where things go

- Root `README.md`: overview, install, first simulation, interfaces, limitations, links. Detail goes under `docs/`; move facts, do not drop them.
- Device and adapter READMEs start from `tools/docs/templates/`; device tables are generated.
- Planned work goes to [the roadmap](../../../docs/ROADMAP.md). The architecture document and accepted ADRs win over guides.
- End pages with the navigation footer their neighbours use; links are relative to the file.
- Badges: flat shields.io style, five or fewer, each linking somewhere useful. None for stars, downloads or manual workflows.

## Screenshots and art

- Capture from the running application (`docs/images/workbench-*.png`: 1600x1000, dark theme). Use a scratch `HOME`, a free port and `VDS4E_WEB_ROOT` set to a fresh web build; a UART device gives live traffic without privileges. No home paths or host names in frame.
- After a UI change, open each referenced image and compare it with the UI.
- Before removing or renaming an image, search Markdown, application sources and release notes for it. Keep a file whose external use cannot be ruled out, and list it for a maintainer.
- Hero art is generated: edit `docs/assets/generate_hero.py`, regenerate, and look at it wide and narrow, dark and light. No scripts, `foreignObject`, animation or remote references.
- Every image has meaningful alt text.

## Drift check

1. Run `.agents/skills/vds4e-precommit/check.sh --docs` (links, anchors, missing READMEs, generated tables).
2. Compare README tables with `device-models/examples/`, `adapters/`, `examples/` and `vds-cli --help`. The checker does not.
3. `CHANGELOG.md` records the change under Unreleased; after a release, move the *on `main`* marks and the version in install commands.

## Isolated workbench for screenshots and visual checks

A plain `vds-server` restores the user's adapters, may ask for authorization and writes to `~/.vds4e`. Set `HOME`, `VDS4E_ADAPTER_STATE`, `VDS4E_FLOW_STATE` and `VDS4E_DEVICE_STORE` to scratch paths, and use a scratch `unix_socket` and a free `control_address`. `VDS4E_WEB_ROOT` is `build/web`; `apps/vds-web/dist` may hold an old build. Start a packaged scenario to get traffic.
