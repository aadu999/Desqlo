// Display names only. Launch authority always comes from the host.
export const labels = Object.freeze({
  codex:"Codex", claude:"Claude Code", opencode:"OpenCode", antigravity:"Antigravity",
  gemini:"Gemini", copilot:"Copilot", freehand:"FreeHand", "cursor-agent":"Cursor Agent",
  aider:"Aider", ollama:"Ollama",
});

export function knownTools(names) {
  return Array.isArray(names) ? Object.keys(labels).filter(key=>names.includes(key)) : [];
}
