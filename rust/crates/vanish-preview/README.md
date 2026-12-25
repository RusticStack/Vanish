# vanish-preview

The browser that agents and the user share: Chrome's headless shell, driven by the server. The app shows its pages as pictures and sends the input back. Runs without Node.

`vanish-preview-wire` has what the app needs too: addresses, sizes, the messages of the stream.

## What it covers

- **Install** (`install`): one pinned version of the headless shell from Chrome for Testing, checked by size and SHA-256, on first use. Linux setup (`setup`, `vanish browser setup`): AppArmor profile, libraries, fonts.
- **Browsers** (`browsers`): one process for each profile, because Chromium locks a profile's folder, and one shared process with a context of its own for each incognito tab. A process starts with its first tab and ends some minutes after its last.
- **Tabs** (`tabs`, `manager`): navigation, dialogs, sign-ins, downloads, file pickers, windows a page opens, sizes, zoom, light and dark, crashes. The tabs of one agent, those of all agents and the windows that the user's pages open in one chat are limited; an agent's tab nobody looks at closes when it was not used for a while.
- **Tools** (`agent`, `tools`): `Preview::tool` answers the browser tools of agents as the original did, `tests/tools.rs` compares.
- **Stream** (`viewer`): JPEG pictures over a WebSocket, only while somebody looks and something changes, each one acknowledged; the user's mouse, wheel, keys, text, dropdowns and control of the tab.
- **Notes** (`viewer/note`): the viewer marks elements, regions and drawings over the page, tries other styles on them, and gets what is marked with a picture. A script of ours draws the marks in a world the page does not see; the page hears nothing of that input and has its styles back afterwards. What a component is called and where its source is comes from `react-grab` (0.1.44, MIT, `src/react-grab`), which reads the page's own React and is told as the page's word.
- **Search** (`viewer/find`): what the user looks for, marked by a script of ours in that same world, though the page could read which places have a mark: across inline elements, in shadow roots and in frames, without regard to case and accents, up to a limit.
- **Right click** (`viewer/place`): what is there (a link, a picture, selected text, a field), for the app's menu, unless the page keeps the click for a menu of its own.
- **For the user** (`viewer/keep`): a picture of what is drawn for the message, and a recording that ends when the user says so or the tab closes. Agents neither stop nor replace it.
- **At rest** (`tabs/painting`): a page nobody looks at or works with for a while is hidden like a tab in the background. It draws no more; its timers and connections go on.
- **Recording** (`recording`): a page of its own turns the pictures into a video, MP4 or WebM as the browser can, up to `MAX_BYTES`.
- **Pictures of pages that agents write** (`shot`, `Preview::picture`): HTML in, a PNG and what the page said out. A process apart from the tabs, a few pages at once, gone soon after the last one.

## How it talks to the browser

Over two pipes with the Chrome DevTools Protocol, in `cdp`. The maintained crates were compared first (December 2026): `chromiumoxide` 0.9.1 and `headless_chrome` 1.0.22 only speak WebSocket, which opens a port that every program of the computer can use, and both compile the whole protocol. The commands used here are about sixty.

What tools promise is Playwright's behavior: snapshots with refs, `role=` and `text=` locators, waiting until an element can take a click. The page side of that is Playwright's own script, unchanged, in `src/playwright` (playwright-core 1.64.1, Apache-2.0, see `LICENSE` and `NOTICE`); a test checks its hash. The steps around it (scroll, wait until still, check what is hit, try again) are ours, in `page/actions.rs`, and follow Playwright's. To update: take `injectedScriptSource` of the new version, change the version here and the hash, run the browser tests.

## Protections

Pages are untrusted. Each line names its test.

| Protection | Test |
| --- | --- |
| Chrome's sandbox is never switched off, there is no option for it; where it cannot start, the user gets the setup command | `protect::no_switch_weakens_the_browser`, `host::a_refused_sandbox_names_the_command` |
| No debugging port: only this process holds the pipes | `protect::no_switch_weakens_the_browser` |
| Only http and https addresses, from agents, the address bar and pages, also after a redirect | `protect::a_page_reaches_no_file_and_no_page_of_the_browser`, `tools` |
| The server's own port: a page cannot use it, because the server asks for its Host, its Origin and the app's header; files it shows are in a sandbox | `vanish-http`, `vanish-assets` |
| Only a page that comes from this computer reaches the servers on it: a website cannot call a dev server on 127.0.0.1 | `page::only_a_page_of_this_computer_reaches_its_servers` |
| The browser that is installed is the pinned one, and its archive writes nothing outside its folder | `install::*` |
| The user's own Chrome and its profiles are never looked for | `browsers` knows only its own folder |
| An agent acts only in its own tabs of its own chat, and not while the user has control | `protect::an_agent_acts_only_in_its_own_tabs`, `stream::the_user_clicks_types_scrolls_and_navigates` |
| A page that an agent wrote reaches public addresses only: all its requests go through a proxy that looks at the address it connects to, no frame of it has WebRTC, and it cannot leave or be asked for again; each has a context of its own, and nothing is installed for it | `shot::a_page_reaches_nothing_of_this_computer`, `shot::a_page_stays_and_is_given_once`, `shot::without_a_browser_nothing_is_installed`, `proxy` |
| A server without a port (over SSH) gives the browser one on 127.0.0.1 that answers only reads of files, each by its own key | `files_door::only_files_can_be_read` in `vanish-server` |
| Profiles share nothing, incognito tabs neither, and leave nothing behind | `protect::profiles_do_not_share_cookies_and_can_be_cleared`, `protect::nothing_is_left_after_the_end` |
| Passwords appear neither in texts nor in pictures for agents | `protect::a_password_is_neither_told_nor_drawn` |
| Downloads go into a folder of their tab with a safe name, are limited in number and size, and end with the tab | `protect::a_download_stays_in_its_folder_and_goes_with_its_tab`, `protect::a_download_that_goes_on_ends_with_its_tab` |
| Files from the user's computer: only for a picker that is open, limited in number and size | `preview::names_of_uploads_stay_in_their_folder`, `stream::questions_files_windows_and_lists_reach_the_user` |
| Limits for tabs, windows, texts, results, console and network entries | `protect::tabs_are_limited`, `protect::a_page_cannot_flood_a_chat_with_windows`, `tools` |
| A page that hangs, or says too much at once, ends neither an agent's turn nor the browser | `protect::a_page_that_hangs_holds_no_action_and_keeps_no_key`, `shot::a_page_that_never_ends_holds_no_other`, `cdp::a_message_that_is_too_long_fails_alone` |

## Tests

`cargo test -p vanish-preview` needs no browser. The others need the pinned shell, `{data folder}/tools/chrome-headless-shell/{platform}/{version}/chrome-headless-shell`, and open only invented pages of a server of their own:

```
VANISH_TEST_BROWSER=<that program> cargo test -p vanish-preview -- --include-ignored
```

`tests/fixtures/tools.json` is what the original answered to `tests/fixtures/scenarios.json`.

## Cost

Measured on 2026-12-24 with the release build of the server and one page at 1280x800, on a PC whose cores were all busy with other builds. Processor time is of one core.

| | Browser | Server | Pictures |
| --- | --- | --- | --- |
| No tab was opened | no process | 12 MB, 0.0 % | |
| Still page, nobody looks | 94 MB, 0.1 % | 12 MB, 0.0 % | none |
| Still page, one viewer | 126 MB, 0.4 % | 13 MB, 0.0 % | none |
| A page that scrolls with every frame, one viewer | 139 MB, 109 % | 14 MB, 5.4 % | 51 a second, 0.7 MB/s |

The app that shows this last page (development host on Windows, a window that is not on screen) works 3 to 4 ms for a frame, 95 of 100 below 10 ms, and takes 20 to 40 % of a core; with a still page it draws nothing but its caret.

## Missing

- Logins and cookies of the user's own browser, passkeys, the PDF viewer (a PDF is downloaded) and the tunnel for browser clients: left out on purpose.
- Selectors that search all frames at once; a ref of a snapshot reaches into every frame.
- Pressed keys and mouse buttons drawn into recordings.
- Chrome's developer tools: their pages need a debugging port and come from the internet.
