# Pasted (fork)

A fork of [Dragynfruit/pasted](https://github.com/dragynfruit/pasted) that reads more paste sites and link protectors, besides Pastebin.

## What is it?

**Pasted** is a free, privacy-respecting frontend for paste sites, written in Rust. It works **without JavaScript**: pages are fetched by the server and rebuilt from scratch, so nothing the upstream site wrote (scripts, trackers, styles, odd links) reaches the visitor, and the visitor's browser never talks to the upstream site.

## Screenshots

![Paste](imgs/paste.png)

## Supported sites

Paste a link in the home page, or replace the site's address with your instance's, as shown:

| Site | On the original site | On Pasted |
| --- | --- | --- |
| Pastebin | `pastebin.com/{id}` | `/{id}` (also `/archive`, `/u/{user}`, `/raw/{id}`...) |
| controlc | `controlc.com/{id}` | `/controlc/{id}` |
| pastelink | `pastelink.net/{id}` | `/pastelink/{id}` |
| keeplinks | `keeplinks.org/p{n}/{id}` | `/keeplinks/p{n}/{id}` |
| rentry | `rentry.co/{id}`, `rentry.org/{id}` | `/rentry/{id}` |
| Telegraph | `telegra.ph/{path}`, `graph.org/{path}`, `te.legra.ph/{path}` | `/telegraph/{path}` |
| JustPaste | `justpaste.it/{path}`, `justpaste.it/ls/{path}/{secret}`, `jpst.it/{code}` | `/justpaste/{path}`, `/justpaste/ls/{path}/{secret}`, `/jpst/{code}` |
| pastes.io | `pastes.io/{slug}` | `/pastesio/{slug}` |
| Pastee | `pastee.dev/p/{id}`, `paste.ee/p/{id}` | `/pastee/{id}` |

Some pastes can't be shown, and say why with a link to the original: those behind a captcha that needs JavaScript, and those encrypted in the browser. Deleted or expired ones say so, with a link to the Wayback Machine.

## Changes from the original

**Pastebin**
- Fixed the Cloudflare 403s and the paste parsing that broke with them.
- Creating pastes is gone: Cloudflare only lets browsers with JavaScript send them to Pastebin. The home page opens links instead.
- Tags show as a list instead of raw brackets.
- A wrong password asks again instead of showing an error.
- The page menu and the print page no longer use JavaScript.
- User icons are no longer cached on the server without limit: they are fetched when asked for, and browsers keep them for 7 days.

**New sites**
- controlc, pastelink (with password, captcha and login pastes), keeplinks (with its captcha, solved by the visitor), rentry (with content warnings), Telegraph, JustPaste (with private links and pastes deleted once read, which are only read when the visitor asks), pastes.io and Pastee.

**Shared**
- Rich pages (rentry, Telegraph, JustPaste, pastes.io, Pastee) are rebuilt with an allow-list sanitizer: only known tags and attributes are written.
- A media proxy (`/proxy?url=`) for images and videos: `https` only, an exact list of allowed hosts, nothing cached on the server. Media from any other host is a link that never loads on its own.
- Pages for pastes that are gone or can't be shown here.
- Per-visitor upstream sessions (captchas, passwords) travel in an encrypted cookie of the visitor's own, scoped to one link.
- Optional outbound proxy for upstream requests, with a per-provider override, and a choice of IPv4 or IPv6.
- Upstream requests run on the blocking thread pool, so a slow site doesn't stall the server.
- `/healthz` and a Docker health check that never reach upstream sites.

**Security**
- Every answer has a strict Content-Security-Policy: no scripts, and nothing loaded from other sites. Relayed images are sandboxed, so an SVG can't run scripts here.
- Hostile pastes (thousands of nested tags, text made to be slow to read) can't crash or stall the server.
- Each provider has a limit of simultaneous upstream requests.
- Addresses Pastebin couldn't have, such as the ones bots try, are answered here without asking Pastebin.

**Build**
- The image is built from source; there is no published image. Builds keep the crate registry and `target/` between runs.

## Self-hosting

```sh
git clone https://github.com/darlopvil/pasted-fork.git pasted
cd pasted
cp docker-compose.example.yml docker-compose.yml
docker compose up -d --build
```

It listens on port `3000` on `0.0.0.0`. `docker-compose.yml` and `.env` are kept out of git, so your own settings and secrets stay local. Keep secrets in `.env` (`chmod 600 .env`).

| Variable | What it does |
| --- | --- |
| `PORT`, `HOST` | Where to listen (`3000`, `0.0.0.0`). |
| `PASTED_IP_FAMILY` | `ipv4`, `ipv6` or `any` (the default) for upstream requests. |
| `PASTED_PROXY` | Proxy for upstream requests: `http://`, `https://`, `socks4://`, `socks5://` or `socks5h://`. |
| `PASTED_PROXY_<PROVIDER>` | The same for one provider (`PASTED_PROXY_PASTEBIN`...); empty means direct. |
| `PASTELINK_LOGIN` | Optional pastelink.net account (its `pslkuid` cookie right after logging in), to show captcha and login pastes. |
| `CONTROLC_SESSION` | Optional controlc.com session cookie, only used if controlc hides a paste from guests. |
| `BANNER` | Optional HTML shown at the top of every page, written as is. Scripts and images from other sites are blocked in it. |

`/healthz` answers `ok` while the server is up, for monitors. `/about` describes the fork and shows the instance's version and build.

## Privacy

This frontend doesn't collect any data. The sites it reads might: their own privacy policies apply to the requests the server makes to them.

## License

MIT, like the original: see [LICENSE](LICENSE).
