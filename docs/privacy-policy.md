# Privacy policy

This page describes ReShiki's application and project website. Updated
2027-01-02. ReShiki is maintained by
[@Ameyanagi](https://github.com/Ameyanagi); its source and documentation are
available in the [project repository](https://github.com/Ameyanagi/ReShiki).

## Local drawing and chemistry

Drawing, file imports and exports, clipboard operations, molecular properties,
chemical name conversion, NMR prediction, structure checks, cleanup, and 3D
calculations run on your computer. They do not upload your drawings for
processing. The desktop app includes the xTB worker. You can use drawing tools and run xTB without downloading a chemistry environment.

Drawings you save, recovery drafts, templates, and preferences can be stored
locally. ReShiki does not provide a drawing-upload or cloud-sync service. Sharing
a saved file, exported figure, or clipboard content with another application is
your choice; that application's handling of it is separate from ReShiki.

ReShiki does not include an automatic usage-analytics or crash-report uploader.
The network features below are separate from local drawing and calculations.

## Optional name lookup and model downloads

Name conversion runs locally by default. **Look up online…** asks before sending the entered name to PubChem at `pubchem.ncbi.nlm.nih.gov`. Choosing **Send name** sends that name only. Each lookup needs a new confirmation. [Name lookup details](chemical-naming-rust.md#look-up-a-common-name-online).

In **Settings → Calculations**, **Download** requests Orb weights from GitHub Releases or PET-OAM-L weights from Hugging Face. You can also request PET-OAM-L in **3D Studio** or by running [`reshiki --cli download-model pet-oam-l`](agent-cli.md#download-model). Administrators can point these downloads to a mirror with `RESHIKI_MLIP_CATALOG_BASE_URL`.

The host and its download infrastructure can receive your IP address, the requested filename and the ReShiki version. ReShiki sends no drawings, crystal structures or calculation results. It checks the download size and SHA-256 digest before installing weights under `mlip-models` in its local application data folder. PET-OAM-L is about 772 MB. An existing verified copy is reused offline.

You can also import a local Orb `.safetensors` file or set `RESHIKI_PET_MODEL` to an existing PET-OAM-L checkpoint. The native PET engine runs locally. Simulations and crystal searches never trigger a download.

## GitHub star request

The desktop app asks once whether you would star ReShiki on GitHub. It asks
after you have exported or copied a drawing five times, on a later day than
your first launch, when you have not touched the window for 30 seconds. It
never asks while you type in a field, drag, or have a menu, panel or dialog
open. It never asks in a drawing from Office or LibreOffice, in the browser
editor, or from the command line. Without a star, the usage prompt can appear
again at most once, in a later feature release such as 0.16.0, at least 90 days
later. This holds whether you
choose **Not now** or quit with the card still open. The count and your answer
stay in `star-prompt.json` in ReShiki's data folder.

GitHub asks for permission to manage stars in the same authorization as
sign-in. After your first sign-in, ReShiki checks with GitHub whether your
account already starred the repo. If the repo is unstarred, the card can
appear as soon as the drawing window is ready, even if you previously chose
**Not now**.
Signed in, ReShiki sends a star to GitHub only when you click **Star on GitHub**.
Signed out, the button opens the project page in your browser.

**ReShiki → Check for updates**, also opened by **Help → About ReShiki**, always
has a **Star on GitHub** button.

## GitHub sign-in and Send

Apart from a check whether you starred ReShiki, before the star card shows
and when you open **About** while signed in, GitHub is contacted only after
you choose **Sign in with GitHub**, open or send a drawing, open **Versions**,
or choose a star.

- **On GitHub:** ReShiki reads the repositories you allowed ReShiki to use, the
  folders you open and the drawings you open or list in **Versions**. **Send**
  writes the drawings you send, an SVG preview of each, and your commit message.
  **New private repository…** creates a private repository. A star click stars
  ReShiki's repository; when signed in, ReShiki also asks GitHub once whether
  you starred it before showing the star card.
- **On this computer:** the sign-in tokens stay in the system credential store
  (Keychain, Credential Manager or Secret Service), never in settings, logs or
  recovery drafts. Drawings opened from GitHub, what GitHub had for each, and
  your saves since the last send stay in the `github` folder of ReShiki's data
  folder. **Sign out** forgets the tokens; your drawings and saves stay.
- Nothing else: no drawings, names or usage go anywhere else.

GitHub handles these requests under its
[privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
See [Keep drawings on GitHub](github.md).

## Update checks

**Automatic update checks are enabled by default.** After startup and when a
cached result expires, ReShiki checks the public GitHub releases API. Stable is
the default channel; you can choose Nightly. Successful results are normally
cached for 24 hours and failed checks for one hour.

The request identifies the ReShiki version in its User-Agent. Like other network
requests, GitHub can receive your IP address and request metadata. Update checks
do not send drawings, clipboard contents, assistant prompts, or signing
credentials. Choosing a download or **Update and restart** also contacts GitHub
and its release-download infrastructure.

To disable automatic checks, open **Settings → Updates** and turn off
**Check for updates automatically**. Manual checks remain available. Automatic checks never
install an update without your action. The current Windows installer does not
offer this preference during installation; it is available in the application.

GitHub handles requests under its
[privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
See the [installation and update guide](https://reshiki.com/guide/install/#updates)
for channel and download behavior.

## Optional Codex assistant

Codex is the default provider. Opening the assistant with Codex selected uses your locally installed
Codex and account, including account and model discovery. Sending a drawing
request uses Codex's configured model service and requires internet access.

Model requests can include your prompt, conversation context, the current drawing,
selection, styles, rendered canvas images, and any source image you attach.
The current drawing and rendered canvas can include embedded pictures. The
assistant is not limited to inspecting only selected atoms. An additional model
review can receive the generated drawing and source image and make further
requests.

ReShiki limits this assistant session to its drawing tools, with shell execution,
web search, external apps, and additional agents disabled. These limits do not
make model processing local. Your Codex account, provider, and data settings
determine how the model service handles the data. For OpenAI, consult
[OpenAI's privacy policy](https://openai.com/policies/privacy-policy/). If you
configure another provider, consult that provider's privacy policy as well.

Ordinary drawing and chemistry do not require connecting the assistant. Read
[Set up Codex](assistant-setup.md#what-happens-when-you-send-a-request) before
sending a request or image.

## Optional local server

In **Settings → Assistant**, choose **Local server** to use an OpenAI-compatible
server on this computer. **Test connection** asks it for its model list.
**Send** shares your request, the conversation text and instructions for
producing a drawing. ReShiki sends no canvas, selection or images in this mode.
Text you type or paste is part of the request. The server's configuration
determines what it keeps and whether it contacts other services. ReShiki
only connects to a loopback IP address and does not fall back to Codex.

## Optional agent API and command line (experimental)

ReShiki has an experimental agent API: `reshiki --mcp`, a Model Context
Protocol (MCP) server for AI clients such as Claude Code, Claude Desktop and
Codex, and `reshiki --cli`, a command line for conversions, renders and
analysis. It is in ReShiki 0.12.0 and later. Both modes run
only when you, or an MCP client you configured, start `reshiki --mcp` or
`reshiki --cli ...`. Neither mode opens a network listener, checks for
updates or sends telemetry. The MCP server makes no network requests.

**Standalone MCP mode.** `reshiki --mcp` talks only to the client that started it, over
standard input and output.

- The client, and the model service it uses, receive what the tools return:
  structures, analysis, rendered images and inspection text of the session
  documents the agent creates or opens, including embedded pictures and
  content that was not selected.
- The standalone server has no access to drawings open in the app.
- Files are read and written only inside folders you grant with
  `--allow-read` and `--allow-write` or in `agent-access.json`. Reading a
  cloud-synced placeholder in such a folder may make your sync client download
  it.
- With `--log-level debug`, ReShiki's stderr lists the granted folders, and
  clients may store stderr in their logs; for example, Claude Desktop keeps it
  in `mcp-server-NAME.log`
  ([connecting local servers](https://modelcontextprotocol.io/docs/develop/connect-local-servers)).
  At other levels stderr counts the granted folders and never carries drawing
  or file content.
- The client's privacy terms, and those of its model service, apply to
  everything it receives.

**Live attachment.** On desktop, turning on **Allow agent connections** in **Settings → Agents** or starting with `RESHIKI_ATTACH=1` enables `reshiki --mcp --attach` through a local socket on macOS and Linux or a named pipe on Windows. This is off by default. Choose which open tabs to share and whether to allow edits. The agent can read the whole of each shared drawing, including content outside the selection. Your client and its model service may receive that content. The attached agent cannot open or save files through ReShiki. Use the agent's name in the status bar to revoke access to a tab or disconnect. [Sharing controls](https://reshiki.com/guide/agents/#share-an-open-drawing).

**Command-line mode.** `reshiki --cli` uses your own file permissions.
Folder grants do not apply. Commands run offline except when you explicitly
request a [PET-OAM-L download](#optional-name-lookup-and-model-downloads)
with `reshiki --cli download-model pet-oam-l`. This command installs the
weights in ReShiki's application data folder.

See [Connect AI agents](https://reshiki.com/guide/agents/) for setup and the
[agent API reference](agent-api.md) for its limits.

## Optional Office integrations

ReShiki's native Office integration uses local files and interprocess
communication. A separately installed Microsoft 365 task pane also loads
Microsoft-hosted Office.js and connects to the local ReShiki companion. Office's
account services and cloud saving remain controlled by Office. Consult
[Microsoft's privacy statement](https://privacy.microsoft.com/en-us/privacystatement)
and the [Office integration guide](../integrations/office/README.md) when using
that optional integration.

## Website and external links

The project website is published through GitHub Pages and served through
Cloudflare. The installation guide makes two requests to the public GitHub
releases API: one for the latest stable release and one for recent releases to
find the newest Nightly. It uses the results to link to the desktop packages.
GitHub's hosting and API privacy practices apply to these requests.

Cloudflare adds [Cloudflare Web Analytics](https://www.cloudflare.com/web-analytics/)
to the website's pages, including the browser preview: each page loads a script
from `static.cloudflareinsights.com` and reports the page address, referrer,
browser type and page-load timing to Cloudflare. It sets no cookies, and the
maintainer sees only aggregate visit counts and timings. Your drawings are never
sent. [Cloudflare's privacy policy](https://www.cloudflare.com/privacypolicy/)
applies.

**Browser preview.** The editor at [reshiki.com/demo](https://reshiki.com/demo/)
runs in your browser, and the files you open or save stay on your computer. To
support offline use after the first visit, the preview registers a service
worker scoped to `/demo/` and stores its own application files (the page,
manifest, icons, JavaScript, WebAssembly and the seven supplied example drawings)
in your browser's Cache Storage.
After the editor opens, it saves the files needed for 2D drawing in the
background. The larger worker for chemistry and image export downloads when a
tool needs it, which can happen automatically on desktop. It is kept in that
cache only if you choose **Keep all tools offline** or an earlier version of the
preview already saved it.
That cache only covers `/demo/` and never stores your own drawings. You can clear it
at any time in your browser's site data settings. The first time a drawing or
file name needs Japanese, Korean or Chinese characters, and the page cannot read
a font installed on your computer, the editor downloads a Noto Sans subset from
[jsDelivr](https://www.jsdelivr.com/terms/privacy-policy-jsdelivr-net) once per
language. That request carries no drawing data.

Links to documentation, sponsors, release downloads, and other sites open those
services in your browser. Their privacy policies apply when you visit them.
Choosing to report a problem on GitHub publishes the information you submit
according to that issue's visibility.

## Questions and changes

Contact the maintainer through the
[project repository](https://github.com/Ameyanagi/ReShiki) with questions about
this policy. Changes to network features or data handling should update this page
alongside the implementation.
