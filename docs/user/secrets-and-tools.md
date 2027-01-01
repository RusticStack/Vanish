# Secrets and tools

## Give an agent a key

Do not write a key into a message: the whole chat goes to the agent's vendor.

- Type `/secret` in the message field, enter a name and the value, and press **Add to message**. The value goes into a private file on the computer where the agent works. The agent's commands can read it for 24 hours. The value stays out of the chat.
- When you paste a key of a known kind, Vanish offers to do this. **Paste as text** puts it into the message after all.
- An agent can ask for a key. A card with a field then shows above the message field. Press **Save securely** or **Decline**.

A key that an agent's program always needs belongs to the account: add it in **Settings → Providers** under the account's environment variables and mark it as sensitive. It is saved and never shown again.

## MCP servers

An MCP server gives agents more tools, such as your issue tracker. Vanish offers a server you add here to every agent. The program running the chat decides which MCP transports it accepts.

1. Open **Settings → Tools** and press **Add server**.
2. Give it a **Name**.
3. Choose how Vanish reaches it. **Command** starts a program on the computer where the agents run, with one argument on each line. **URL** is for a server on the network.
4. Add environment variables or headers if it needs them. Mark a key as **Secret** and it is not shown again.

Instead of a value you can write `${NAME}`. Vanish then reads the variable `NAME` of its server's own environment. `${NAME:-text}` uses the text when there is no such variable. If a variable is missing and has no text, agents do not get this MCP server.

The pencil beside a server changes it, the bin removes it.

Servers you set up in Claude Code, Codex or Antigravity itself keep working in Vanish. Those of Codex and Antigravity are listed under **Found in your agents**. Adding one copies it to Vanish, so that the other agents get it too.

Some servers want you to sign in. Press **Sign in** beside the server, or on the card in the chat that needs it, and finish in your browser. Each agent's program signs in for itself. To sign in once for all of them, turn on **MCP gateway** in **Settings → Labs**. Agents use it from their next start.

## Skills

A skill is a set of instructions that the agent's own program finds in your project or your home folder. Type `$` in the message field to see those of the account you chose. To have them in the `/` list too, turn on **Show skills in slash menu** in **Settings → Chat**, under **Advanced**.

## What agents can do in Vanish

Agents in Vanish have tools for Vanish itself. You ask in plain words. For example, an agent can:

- start helpers and new chats, read other chats and send them messages,
- give part of the work to another model or another vendor's agent,
- let [other models review a change](#let-other-models-review-a-change),
- set up [scheduled tasks and workflows](workflows.md),
- link and watch [pull requests](files-and-git.md),
- move its work into a worktree,
- add projects and change settings.

An agent can never do more than its chat may. Projects, settings and workflows need a chat with **Full access**, and an agent cannot give another chat more rights than its own.

Codex can ask before it uses one of these tools. Those you chose to always allow are in **Settings → Tools** under **Always allowed tools**, where **Revoke** takes one back.

## Let other models review a change

One model wrote a change, and others try to break it. Ask for it in the chat that has the change, for example: "Let models of other vendors review this change". Vanish hands your agent a guide for it. An agent never starts such a review by itself.

1. Your agent gives the change to one or two models of the other vendors you use in Vanish. If you use only one vendor, it takes another model of that one. You can name the models yourself.
2. These helpers read and try things out, but change nothing in your project.
3. Your agent runs again what they claim. It reports only what a command has shown, and says how many claims it could not prove.

Each helper uses your plan with its vendor and gets the text of the change. Helpers have the same permissions as the chat. If the chat asks you before it runs commands, the helpers ask you too.

## Use Vanish from a program of your own

A coding agent that you start yourself, such as Claude Code in a terminal, can use these tools too while Vanish runs on the same computer. **Settings → Environments** shows the address under **Address for agents**, with the command that adds it to Claude Code. Such an agent may do everything you may do in Vanish.
