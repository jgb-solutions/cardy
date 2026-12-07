# Cardy

## Architecture picture

`architecture/` holds a one-page picture of how this repo works, shown in the README. Any change to the
architecture (hosting or the deploy path, data stores, services, outside sources, scheduled jobs, or
how this repo connects to our other apps) updates the SVG and re-renders the PNG **in the same PR**
(steps in `architecture/README.md`). The ready line to Control Center says
`Architecture: updated` or `Architecture: unchanged`. This repo is public: keep the picture public-safe
(no internal hostnames or IPs, limits or budgets, sign-in or token details, secret or env names, server
names or sizes).
