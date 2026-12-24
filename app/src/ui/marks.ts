// The symbols and emojis offered for a project or a group.
import type { IconName } from "./icon";

export const symbols: readonly { title: string; names: readonly IconName[] }[] = [
  { title: "Work", names: ["briefcase", "kanban", "list-todo", "clipboard-list", "calendar", "target", "flag", "trophy", "presentation", "chart-line", "chart-pie", "users", "message-square", "mail", "inbox", "megaphone", "handshake"] },
  { title: "Code", names: ["folder-code", "code-2", "terminal", "braces", "bug", "git-branch", "git-pull-request", "git-merge", "git-commit-horizontal", "server", "database", "cpu", "bot", "sparkles", "workflow", "blocks", "puzzle", "cloud-cog"] },
  { title: "Files", names: ["folder", "folder-open", "folder-git-2", "file", "file-text", "file-code", "files", "archive", "book-open", "notebook-pen", "bookmark", "image", "paperclip", "package"] },
  { title: "Status", names: ["circle-check", "circle-alert", "circle-dot", "clock", "hourglass", "timer", "eye", "shield-check", "lock", "flame", "zap", "star", "heart", "pin", "bell"] },
  { title: "Objects", names: ["rocket", "wrench", "cog", "lightbulb", "flask-conical", "key", "palette", "pen-tool", "camera", "music", "gamepad-2", "gift", "coffee", "shopping-bag", "brain"] },
  { title: "Places", names: ["cloud", "globe", "smartphone", "monitor", "layers-3", "house", "map", "compass", "plane", "leaf", "sun", "moon"] },
];

export const emojis: readonly { title: string; entries: readonly { emoji: string; name: string }[] }[] = [
  {
    title: "Work and tech",
    entries: [
      { emoji: "💻", name: "Computer" },
      { emoji: "🖥️", name: "Desktop" },
      { emoji: "⌨️", name: "Keyboard" },
      { emoji: "📱", name: "Mobile" },
      { emoji: "🌐", name: "Web" },
      { emoji: "🤖", name: "Robot" },
      { emoji: "🧠", name: "Brain" },
      { emoji: "⚙️", name: "Gear" },
      { emoji: "🛠️", name: "Tools" },
      { emoji: "🧪", name: "Test tube" },
      { emoji: "🗄️", name: "Database" },
      { emoji: "☁️", name: "Cloud" },
      { emoji: "📦", name: "Package" },
      { emoji: "🔒", name: "Lock" },
    ],
  },
  {
    title: "Ideas and status",
    entries: [
      { emoji: "🚀", name: "Rocket" },
      { emoji: "✨", name: "Sparkles" },
      { emoji: "⚡", name: "Lightning" },
      { emoji: "🔥", name: "Fire" },
      { emoji: "💡", name: "Idea" },
      { emoji: "🧩", name: "Puzzle" },
      { emoji: "📊", name: "Chart" },
      { emoji: "📚", name: "Books" },
    ],
  },
  {
    title: "Fun and life",
    entries: [
      { emoji: "🎮", name: "Game" },
      { emoji: "🎵", name: "Music" },
      { emoji: "🎬", name: "Movie" },
      { emoji: "🖼️", name: "Picture" },
      { emoji: "🛍️", name: "Shopping" },
      { emoji: "🦄", name: "Unicorn" },
      { emoji: "🐙", name: "Octopus" },
      { emoji: "🌱", name: "Seedling" },
    ],
  },
];
