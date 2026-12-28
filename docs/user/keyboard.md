# Keyboard

These are the shortcuts Vanish starts with. The command palette, `Ctrl+K`, finds everything by name. Write `>` first to see only commands.

## Around the app

| Keys | What they do |
| --- | --- |
| `Ctrl+K` | Command palette |
| `Ctrl+,` | Settings |
| `Ctrl+B` | Hide or show the chat list |
| `Ctrl+Alt+B` | Panel on the right |
| `Ctrl+Alt+E` | Make that panel large or small |
| `Ctrl+T` | List of what the panel can open |
| `Ctrl+Shift+B` | The chat's card at the top right |
| `Ctrl+J` | Terminal |
| `Ctrl+D` | Diff |
| `Ctrl+Alt+G` | Git remotes and large files |
| `Ctrl+Shift+J` | Browser |
| `Ctrl+U` | Usage |
| `Ctrl+W` | Close the open tab of the panel |
| `Ctrl+Shift+T` | Open the closed tab again |
| `Ctrl+[` and `Ctrl+]` | Back and forward |
| `F6` and `Shift+F6` | Next and previous part of the window |
| `Ctrl++`, `Ctrl+-`, `Ctrl+0` | Larger text, smaller text, normal size |
| `Ctrl+Shift+9` in any app | Put a picture of its window into your message, once **Settings → SnapShots** is on |

## Chats

| Keys | What they do |
| --- | --- |
| `Ctrl+N` or `Ctrl+Shift+O` | New chat |
| `Ctrl+Alt+N` | New chat without a project |
| `Alt+N` | New chat in the folder and on the branch of this one |
| `Alt+A` | Go to the subagents that work now |
| `Ctrl+Tab` or `Ctrl+Shift+]` | Next chat |
| `Ctrl+Shift+Tab` or `Ctrl+Shift+[` | Previous chat |
| `Ctrl+1` to `Ctrl+9` | Go to that chat in the list |
| `Ctrl+F` | Find in the chat |
| `Ctrl+Shift+P` | Pin |
| `Ctrl+Shift+S` | Settle |
| `Ctrl+Z` | Take back a settle, snooze, unpin, archive or discarded draft |
| `Ctrl+Shift+C` | Copy a link to the chat |
| `Ctrl+Shift+K` | Copy the number of its pull request |
| `Esc` | Stop the agent, when the message field is empty |

## Message field

| Keys | What they do |
| --- | --- |
| `Enter` | Send |
| `Shift+Enter` | New line |
| `Ctrl+Enter` in a new chat | Start it in the background |
| `Ctrl+Enter` while the agent works | Send the other way: steer instead of queue, or queue instead of steer |
| `Ctrl+Enter` in another chat | Send and go to the next chat |
| `Ctrl+Alt+Enter` | Send and open a new chat |
| `Ctrl+Shift+Enter` | Send the first waiting message now |
| `Alt+Up` | Edit the last waiting message |
| `Ctrl+S` | Put the message aside |
| `Ctrl+Shift+M` | Choose the model |
| `Ctrl+Shift+E` | Choose how much it thinks |
| `Ctrl+Shift+,` and `Ctrl+Shift+.` | Think less, think more |
| `Ctrl+Shift+A` | Choose the permissions |
| `Ctrl+Shift+X` | Choose where the chat works |
| `Ctrl+Shift+G` | Choose the branch |
| `Ctrl+Shift+L` | Work in the previous worktree |
| `Ctrl+Shift+H` | Choose the computer |

**Settings → Chat → Send shortcut** changes whether `Enter` or `Ctrl+Enter` sends.

## Files, terminal, browser

| Keys | What they do |
| --- | --- |
| `Ctrl+P` | Go to a file |
| `Ctrl+Shift+F` | Search in files |
| `Ctrl+O` | Open in your editor |
| `Ctrl+N`, `Ctrl+W` in a terminal | New terminal, close it |
| `Ctrl+D`, `Ctrl+Shift+D` in a terminal | Split to the right, split downwards |
| `Ctrl+Alt+[`, `Ctrl+Alt+]` in a terminal | Previous and next terminal |
| `Ctrl+R`, `Ctrl+L`, `Ctrl+F` in the browser | Reload, go to the address, find on the page |

While a terminal has the focus, most other shortcuts go to the program in it.

## Change them

Open **Settings → Keybindings**. Click a shortcut and press the new keys. The page tells you when something else uses the same keys. The menu of a row has **Reset to default** and **Unassign**. **Add keybinding** gives a command a second shortcut, or one to a command that has none, such as a [project action](terminal.md).

**When** says in which situation a shortcut works, for example only while the terminal has the focus. The keys for the text size and `Ctrl+,` are fixed.

Shortcuts are saved on the server, in `keybindings.json`. **Open keybindings.json** shows the file.
