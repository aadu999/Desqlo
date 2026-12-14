const samples = [
  ["macOS · View only", "Run the test suite", "Codex · 42 tests passed", "Completed"],
  ["Ubuntu · View only", "Review the latest changes", "Claude Code · Reading 3 files", "Running"],
  ["Linux · Headless", "Check the build logs", "OpenCode · Review required", "Waiting"]
];
const buttons = document.querySelectorAll(".devices button");
buttons.forEach((button, index) => button.addEventListener("click", () => {
  buttons.forEach(item => item.setAttribute("aria-pressed", String(item === button)));
  document.querySelector(".screen").dataset.device = index;
  [".session span", ".task strong", ".task samp", ".task b"].forEach((selector, i) => {
    document.querySelector(selector).textContent = samples[index][i];
  });
}));
document.querySelector("#copy").addEventListener("click", async () => {
  const code = document.querySelector("code");
  const feedback = document.querySelector("#feedback");
  try {
    await navigator.clipboard.writeText(code.textContent);
    feedback.textContent = "Command copied";
  } catch {
    window.getSelection().selectAllChildren(code);
    feedback.textContent = "Command selected. Use your usual copy shortcut.";
  }
});
