const one = selector => document.querySelector(selector);
function choices(selector, update) {
  const buttons = document.querySelectorAll(selector);
  buttons.forEach((button, index) => button.addEventListener("click", () => {
    buttons.forEach(item => item.setAttribute("aria-pressed", String(item === button)));
    update(button, index);
  }));
}
const reduced = matchMedia("(prefers-reduced-motion: reduce)");
const tasks = [
  ["Run the checkout tests", "42 passed"],
  ["Review the API changes", "Reviewed"],
  ["Inspect the build logs", "No errors"]
];

// Each illustration has its own playback clock. Only advance while in view.
function demo(root, render) {
  const player = root.querySelector(".player");
  const [toggle, replay] = player.querySelectorAll("button");
  const progress = player.querySelector("progress");
  let paused = reduced.matches, visible = false, frame, last;
  let elapsed = paused ? 14500 : 0;
  const duration = 17000;
  function draw() {
    progress.value = 100 * elapsed / duration;
    render(elapsed);
  }
  function tick(now) {
    if (now - last >= 40) {
      elapsed = (elapsed + Math.min(100, now - last)) % duration;
      last = now;
      draw();
    }
    frame = requestAnimationFrame(tick);
  }
  function sync() {
    cancelAnimationFrame(frame);
    const running = visible && !paused && !document.hidden;
    root.classList.toggle("running", running);
    toggle.textContent = paused ? "Play" : "Pause";
    if (running) {
      last = performance.now();
      frame = requestAnimationFrame(tick);
    }
  }
  function pause() { paused = true; sync(); }
  toggle.onclick = () => { paused = !paused; sync(); };
  replay.onclick = () => { elapsed = 0; paused = false; draw(); sync(); };
  reduced.addEventListener("change", () => { if (reduced.matches) pause(); });
  document.addEventListener("visibilitychange", sync);
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    sync();
  }, {threshold: .1}).observe(root);
  player.hidden = false;
  draw();
  sync();
  return pause;
}
function setText(element, text) {
  if (element.textContent !== text) element.textContent = text;
}
const nodes = [...document.querySelectorAll(".node")];
const routes = [...document.querySelectorAll(".flow g")].map(group => {
  const path = group.querySelector("path");
  return {group, path, length: path.getTotalLength(), dot: group.querySelector("circle")};
});
function highlight(index, task, result) {
  setText(one(".readout strong"), task);
  setText(one(".readout samp"), result);
  nodes.forEach((node, i) => {
    if (node.getAttribute("aria-pressed") !== String(i === index))
      node.setAttribute("aria-pressed", String(i === index));
  });
}
const pauseMap = demo(one(".map"), time => {
  const active = Math.floor((time - 2400) / 3600);
  if (active < 0) highlight(-1, "Split a release check", "3 tasks");
  else if (active >= 3) highlight(-1, "Review the results", "3 complete");
  else highlight(active, tasks[active][0], time < 2400 + active * 3600 + 2050 ? "Running" : tasks[active][1]);
  routes.forEach(({group, path, length, dot}, i) => {
    const age = time - 2400 - i * 3600;
    const sending = time < 2400;
    const fraction = sending ? (time / 1200) % 1 :
      age < 2050 ? (age / 1025) % 1 : 1 - (age - 2050) / 1550;
    group.classList.toggle("lit", sending || active === i);
    if (!sending && active !== i) return;
    const point = path.getPointAtLength(fraction * length);
    dot.setAttribute("cx", point.x);
    dot.setAttribute("cy", point.y);
  });
});
choices(".node", (_, index) => {
  pauseMap();
  routes.forEach(({group, path, length, dot}, i) => {
    group.classList.toggle("lit", index === i);
    const point = path.getPointAtLength(length * .78);
    dot.setAttribute("cx", point.x);
    dot.setAttribute("cy", point.y);
  });
  highlight(index, ...tasks[index]);
});
const events = [
  [0, "Split request into three assignments"],
  [1300, "Destinations reviewed • sending tasks"],
  [2600, "Codex → running checkout tests"],
  [4600, "Studio Mac → 42 tests passed"],
  [6100, "Claude Code → checking API changes"],
  [8300, "Ubuntu PC → review ready"],
  [9800, "OpenCode → reading build logs"],
  [11800, "Build server → no errors found"],
  [13500, "All results ready for your review"]
];
const rows = [...document.querySelectorAll(".plan li")];
one(".console").hidden = false;
demo(one(".plan"), time => {
  const [start, message] = events.filter(([start]) => time >= start).at(-1);
  setText(one(".console samp"), message.slice(0, 1 + Math.floor((time - start) / 26)));
  rows.forEach((row, i) => {
    const age = time - events[2 + 2 * i][0];
    const status = age < 0 ? "Queued" : time < events[3 + 2 * i][0] ? "Running" : "Done";
    if (row.dataset.state !== status) {
      row.dataset.state = status;
      setText(row.querySelector("span"), status === "Done" ? tasks[i][1] : status);
    }
  });
});
const chapters = ["aether", "desktop", "files", "configure", "health"];
choices(".options button", (button, index) => {
  const image = one("figure img");
  if (!reduced.matches) image.animate([{opacity:.35, transform:"translateY(6px)"}, {opacity:1,transform:"none"}], {duration:280});
  image.src = "docs/img/" + button.dataset.shot + ".png";
  image.alt = button.childNodes[1].textContent + " in Desqlo";
  one("figure > a").href = image.src;
  one("figcaption a").href = "docs/#" + chapters[index];
});
const goals = [
  "Install Server with its built-in host on this desktop. Choose 1, then local access. Let the installer enroll this computer.",
  "Join my existing gateway with desktop Agent only. Choose 2. Use Agent → Enroll and let me supply the verified HTTPS origin and one-time code locally.",
  "Install a local headless Server and observer. Choose 3 and keep the foreground terminal open.",
  "Join my existing HTTPS gateway with a headless observer. Choose 4. Let me enter the one-time code locally. Keep the foreground terminal open.",
  "Upgrade the installed desktop apps. Choose 5. Keep existing processes and the connector running. Leave my pairing and data in place.",
  "Check for built-in Direct HTTPS before installing. Stop if the selected package lacks it. Explain public DNS and TCP 443 forwarding. Choose 1, then 4 in the access menu. Leave certificate consent, credentials and sharing confirmation to me. See https://desqlo.pages.dev/docs/#direct."
];
const feedback = one("#feedback");
function promptText() {
  feedback.textContent = "";
  one("#prompt pre").textContent = `Goal
${goals[one("#goal").selectedIndex]}

Setup
1. Check OS, CPU, desktop session, existing Desqlo apps and enrollment status without reading private files. Stop on a conflict or unsupported platform. See https://desqlo.pages.dev/docs/#install.
2. Download https://desqlo.pages.dev/install.sh to a private temporary directory using curl -fsSL. Verify SHA-256 6f27c9373edcec98e1f42d478dbf33575481cfbf3b1cdcc77147d2bf4aeaf88c. Stop if it differs.
3. Run the verified file with sh in my interactive terminal as my regular user. Follow the goal above. Hand password, sudo, pairing and OS permission prompts to me locally. Never collect secrets in chat, logs or screenshots.

Boundaries
Keep access view-only. Do not start desktop sharing, expose a tunnel, enable operator access, install coding tools, reset credentials or replace an identity.

Verification
Check the installed components and enrollment status. For a new gateway verify the localhost login page if running. Report what is running, remaining owner actions, and how to stop and restart safely.`;
}
promptText();
one("#goal").addEventListener("change", promptText);
const labels = ["Copy command", "Copy prompt", "Copy skill"];
choices(".modes button", (button, index) => {
  const mode = button.dataset.mode;
  for (const pane of document.querySelectorAll(".body > div[id]")) pane.hidden = pane.id !== mode;
  one("#copy").textContent = labels[index];
  feedback.textContent = "";
  const source = one("#source");
  source.textContent = index === 2 ? "Download SKILL.md ↓" : "Review installer ↗";
  source.href = index === 2 ? "desqlo-install/SKILL.md" : "install.sh";
  source.toggleAttribute("download", index === 2);
});
one("#copy").addEventListener("click", async () => {
  const content = one(".body > div:not([hidden]) pre");
  try {
    await navigator.clipboard.writeText(content.textContent);
    feedback.textContent = "Copied!";
  } catch {
    window.getSelection().selectAllChildren(content);
    feedback.textContent = "Selected. Use your copy shortcut.";
  }
});
one("[data-open=prompt]").addEventListener("click", () => one("[data-mode=prompt]").click());
