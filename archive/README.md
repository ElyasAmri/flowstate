# Archive — hackathon demo assets

Frozen assets from the hackathon submission (July 2026). Nothing here is part
of the product; it is kept for reference and is not built by CI or the npm
workspaces.

| Directory | What it is |
| --- | --- |
| `presentation/` | The slide deck (Vite + reveal.js), incl. the synced citizen-phone demo overlay |
| `video/` | The demo video project (Remotion 4 + React 19) and the Playwright app-capture script |
| `crc/` | Android phone remote for the slide deck (Kotlin + Jetpack Compose; standalone Gradle project) |

## Resurrecting a project

These were npm workspaces; they are no longer listed in the root
`package.json`, so their dependencies are not installed by `npm install`. To
run one again, either re-add it to the root `workspaces` array temporarily or
`npm install` inside its directory. Each project's own `package.json` declares
everything it needs (`video/` additionally needs `ffmpeg-static` and
`playwright`, declared in its devDependencies). `crc/` builds with its own
`./gradlew`.
