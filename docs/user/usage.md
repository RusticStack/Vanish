# Usage

## Limits of your plan

Claude and Codex tell Vanish how far you are into your limits and when they reset. You see this:

- in the account under **Settings → Providers → Limits**,
- in the chat's panel at the top right,
- on the Usage page (`Ctrl+U`) under **Limits**,
- in the rings on the Usage button at the bottom of the chat list, one for each agent that reports limits. The upper half is the 5-hour limit, the lower half the week. A half gets thicker and yellow when 20% or less is left, and thicker still and red at 10%. Point at the button for the numbers and the times of the resets.

Vanish shows no usage limits for Antigravity, Devin or Grok Build.

By default you see what is left. **Settings → General → Show usage consumed** shows what is used instead.

## When a limit is reached

The chat stops with a notice. You can:

- press **Resume at reset**, and the chat goes on by itself when the limit resets,
- press **Snooze until reset** to put the chat out of the way until then,
- choose another account or model in the composer and go on now.

To make the first two happen every time, turn on **Resume after usage limits** and **Snooze until limits reset** in **Settings → Threads**. Vanish does not change the account for you.

## Tokens and cost

The Usage page also shows **Tokens** and **Cost** for the past 24 hours, 7, 30 or 90 days. The breakdown below is by model, chat, hour or day, and account.

A chat counts together with its subagents. **Outside of chats** is what you used in terminals and other apps, and in chats you have deleted since.

To see what one chat has used since it began, right-click the chat's panel (on the phone, touch and hold it) and choose **Tokens and cost**. The numbers change when the agent finishes a turn.

The numbers come from the files the agents' own programs write on that computer, so work outside Vanish counts too. Vanish asks once which agents it may read. You can change this for each account with **Usage access** in **Settings → Providers**.

The cost is an estimate of what the same work costs at API prices. It is not what you pay for a subscription. A model without a known price counts as **Unpriced**. Give it a price, or change one, under **Model prices**.
