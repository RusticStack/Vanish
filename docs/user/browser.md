# Browser

The built-in browser shows a page next to the chat, such as the app you are building. `Ctrl+Shift+J` opens and closes it.

The browser runs on the computer where the project is. With a project on a server, `localhost` is therefore the server's own, and a dev server there opens without any setup. The phone shows the same pages.

## Start

The first time, Vanish downloads the browser. Type an address or a search, or pick one of the **Local servers** that run on that computer.

On a Linux computer the browser can miss libraries or the right to use its sandbox. Vanish then shows the command to run once: `vanish browser setup`. See [Command line](command-line.md).

## Tell the agent about a page

Press **Mark something on the page for the agent**. Select elements, mark a region or draw. Under **Styles** you can try other colors and sizes on what you marked. Write what should change and press **Add to message**, or send it at once. The note goes to the agent with a picture of the page.

**Add a picture of the page to the message** takes only the picture. **Record the page** makes a video of what you do on it.

## Let agents use it

Agents can open pages, click, type and look at the result. You see their page over the chat, and **Take control** lets you use it yourself. **Settings → Browser → Agent browser access** turns this off, also for one project.

## Sizes and looks

**Show device toolbar** gives the page the size of a phone, a tablet or any other width and height. The menu also has zoom, light or dark appearance, and **Hard reload**.

**Show console** in the menu lists below the page what it logged: messages, warnings and errors, each with the place it comes from. **Clear** empties the list for you, not for the agent.

`Ctrl+F` finds text on the page. A right click offers what fits the place: open or copy a link, copy the address of a picture, go back, reload.

**Float preview over chat** keeps the page in sight while the panel is closed or shows something else. From there, **Open in its own window** gives it a window you can put on another screen.

## Profiles

A profile keeps its own cookies and sign-ins, so you can be signed in to a site as two people. Add profiles in **Settings → Browser → Browser profiles**, and choose one when you open a tab. An incognito tab keeps nothing.

The built-in browser does not know the sign-ins of your own browser. Sign in again where you need it.

## Good to know

- Links from chats and terminals open in your own browser or in Vanish. Choose with **Settings → Browser → Open links in**.
- The search engine, the size, the zoom and the appearance of new tabs are on the same settings page.
- Only pages with `http` and `https` addresses open. A PDF is downloaded.
- Tabs are not opened again after Vanish restarts.
