# Chats

## Start a chat

Press `Ctrl+N`. A new chat takes the project of the one you were in. Before the first message, choose:

- **Model** and how much it thinks.
- **Permissions**: see below.
- **Build** or **Plan**. In Plan the agent writes a plan and waits for your word before it does the work.
- **Workspace**: **Current checkout** works in the project's folder. **New worktree** gives the chat its own copy on its own branch, so that chats do not disturb each other. **Previous worktree** goes on in one you used before. The workspace is fixed once the chat has begun.
- **Branch**: where a new worktree starts. **Start from remote** takes the newest commit from the remote.
- **Repositories**: in a project with several repositories, those the new worktree gets.
- **Run on**: the computer, when you use more than one. `Ctrl+Shift+H` opens the list.

`Ctrl+Enter` starts the chat in the background, so that you can write the next one.

To give the first message to several models, hold `Shift` while you click them in the model list. Each one gets a chat and a new worktree of its own.

## Permissions

| Mode | What the agent may do |
| --- | --- |
| **Supervised** | Asks before commands and file changes. |
| **Auto-accept edits** | Changes files, asks before other actions. |
| **Auto** | The agent approves routine actions and asks about others. |
| **Full access** | Runs commands and changes files without asking. Claude Code calls it bypass permissions, Codex danger-full-access. |

Claude Code refuses some actions by itself, mostly in **Auto**. Often it finds another way. If it ends its work there, the chat shows **Needs you** and says what was refused. Then tell it how to go on, or choose another mode and send a message.

Set the mode for new chats in **Settings → Threads → Permissions**. It starts as Full access, for Claude Code, Codex and Antigravity alike. Devin offers the modes its CLI reports. Grok Build starts with approvals required. You can only select modes the agent offers.

## Write a message

- `@` names a file, a folder, another chat, a project or a model.
- `$` names a skill of the agent. Only you can run a skill this way: in a message from another agent, from a workflow or from a pull request the name is only text. `:` puts the text of a skill into the message instead, so that you can change it.
- `/` lists commands: those of the agent, such as `/compact`, and those of Vanish.
- Paste, drop or attach files up to 50 MB each. A long text you paste becomes an attachment. Click an attached picture to see it large and to draw on it.
- A **SnapShot** is a picture of another app's window in your message. Turn it on in **Settings → SnapShots**, then press `Ctrl+Shift+9` in any app. Vanish comes to the front with the picture attached, and tells the agent the names of the app and the window. If Vanish itself is in front, it asks which window you mean, as **Take a SnapShot of a window…** in the command palette does. On Linux the desktop asks what to capture. The picture stays only in your message.
- `Ctrl+S` puts a message you have not sent aside. You can take it back in any chat. The original stays in the stash until the draft and its attachments are saved. If the transfer fails, retry it in the same draft.
- **Copy prompt link** in the command palette makes a link that opens Vanish with your text in a new chat. Nothing is sent until the person who opens it presses send. **Copy prompt link with repo and model** also names the project and the model.

With **Suggest next prompt** in **Settings → Threads**, the empty message field shows a likely next message after a turn. `Tab` takes it. Each suggestion is one more request on your plan.

| Command | What it does |
| --- | --- |
| `/model` | Change the model. |
| `/side` or `/btw` | Ask something in a side chat. |
| `/fork` | Continue in a new chat from the last answer. Choosing the suggestion leaves the rest of your draft in the original chat. |
| `/clear` | Start the agent afresh. The earlier messages stay visible to you. |
| `/usage-limits` | See how much is left of the account. |
| `/secret` | Give the agent a key without writing it in the chat. See [Secrets and tools](secrets-and-tools.md). |

## While the agent works

A message you send now either waits for the turn to end (**Queue**) or goes into the running turn (**Steer**). Choose the usual way in **Settings → Chat → Follow-up behavior**. `Ctrl+Enter` sends the other way. You can move, edit, remove or send a waiting message now.

A message that you edit is not sent before you save or cancel, and neither are those behind it. If you close the app meanwhile or its connection breaks, they go out as they were after two minutes. If the message is still waiting when you return, **Edit** opens the unfinished draft on this device.

A waiting message keeps the permissions and the **Build** or **Plan** it was sent with, whatever you choose for the chat afterwards. It shows them where they differ from the chat's, and you change them while you edit it. Only when you give the chat fewer permissions do they hold for waiting messages too. A message with other permissions or another mode than the running turn does not go into it, but waits for the next one.

`Esc` stops the agent when the message field is empty.

When the agent needs an approval, click your answer or press its number, with `Alt` held while the cursor is in the message field. You can also write what it should do instead. Questions work the same way: choose an answer or write your own.

When a plan is ready, press **Implement** or **Implement in a new chat**, or write what to change in it.

## Long chats

The gauge in the message field shows how full the agent's memory of the chat is; where there is little room it is in the menu **…**. Press it for the numbers and the limits of your plan. Claude Code also says there what fills it: messages, tools, each MCP server and each memory file. It is asked only when you open the gauge and only while its program runs, and that uses nothing of your plan. How much Claude Code fills before it shortens the chat can be less than the model holds. The gauge measures against that as soon as it is known: from your settings, or from Claude Code once you have opened the gauge.

Agents shorten a long conversation by themselves. `/compact` does it at once. If a conversation with Claude Code has grown too large for a message, Vanish has it shortened once and sends the message again.

## Go back

**Edit from here** on one of your messages goes back to before it, and your text returns to the message field. The files stay as they are: your own commits are the way back for them.

If you want Vanish to take the files back too, turn on **Settings → Threads → Save files with each turn**. It then keeps a copy of them in the repository's Git data before and after each turn. **Edit from here** offers **Revert files too** in chats with a worktree, which also undoes your own edits there, and the diff can show a single turn. When you turn it off again, the copies stay until their chat is deleted.

**Fork from this response** starts a new chat from that point and leaves this one as it is.

## Side chats and subagents

A side chat knows what the chat is about but does not disturb it. Select text in an answer and choose **Ask in side chat**, or type `/side`. **Add to chat** brings the result back.

Agents can start helpers of their own, called subagents. While they work, a list above the message field shows each one: its name, kind and model, what it does right now, how many tools and tokens it has used as far as its program says so, and for how long. Press one to watch it beside the chat, or press the square to stop it. On a phone the list is one line until you tap it.

`Alt+A` goes to that list. `Up` and `Down` move, `Enter` opens, `X` stops, and `Esc` goes back to the message field.

When an agent starts a subagent and the window is wide enough, the **Subagents** panel opens beside the chat. It has everyone, also those that are done. It does not open while something else is open there, and once you close it in a chat, it stays closed in that chat. Turn this off with **Settings → Chat → Open subagents on their own**.

An agent can also start whole chats when you ask it to. They stand in the chat list like any other, on a card in the answer that shows how they are doing, and in the list above the message field while they work.

To start one yourself with the same folder, branch and model, press `Alt+N`, or choose **New thread on …** in the menu at the chat's title. Write its first message, and press `Ctrl+Enter` to start it in the background.

## Another model or account

Change the model in the message field at any time. The next message uses it. When you switch providers, the new agent gets what was said so far, shortened when it is long.
