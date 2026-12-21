// Pure draft planning. The caller supplies currently eligible slots and checks
// them again at dispatch. A role is an instruction, never a permission scope.
const templates = {
  investigate: [
    "Reproduction · Identify the smallest reproducible case and expected versus observed behavior.",
    "Diagnosis · Trace the likely cause, cite supporting evidence and name a competing explanation.",
    "Regression · Propose a focused test that distinguishes the possible causes.",
    "Mitigation · Compare the smallest safe fix with a temporary workaround and list risks.",
  ],
  release: [
    "Readiness · Identify release blockers and evidence of what is already working.",
    "Compatibility · Check affected platforms, configuration changes and upgrade paths.",
    "Verification · Design a smoke test with explicit pass criteria and failure signals.",
    "Recovery · Outline safe rollback steps and data that must survive a rollback.",
  ],
  plan: [
    "Design · Map the affected components and propose the smallest useful implementation.",
    "Validation · Define acceptance tests including one realistic failure case.",
    "Risk · Identify permission, privacy and compatibility concerns and suggest mitigations.",
    "Experience · Walk through the user journey and flag confusing steps and missing feedback.",
  ],
};

export function localDraft(goal, capacity) {
  const text = goal.trim().replace(/\r?\n/g," ");
  if (!text || /[\x00-\x08\x0b-\x1f\x7f-\x9f]/.test(text) || new TextEncoder().encode(text).length > 6000)
    throw Error("Enter a plain-text goal up to 6,000 bytes.");
  if (!Number.isInteger(capacity) || capacity < 1)
    throw Error("Unlock a computer with an idle task agent first.");
  const kind = /\b(error|fail(?:ed|ure|ing)?|broken|bug|crash(?:es|ed)?|debug|investigate|fix|regression)\b/i.test(text)
    ? "investigate" : /\b(release|ship|deploy|rollout|upgrade|migration)\b/i.test(text) ? "release" : "plan";
  // Merge roles on small pools, so a one-agent plan still covers validation.
  const parts = Array.from({length:Math.min(capacity,4)},()=>[]);
  templates[kind].forEach((role,i)=>parts[i % parts.length].push(role));
  return parts.map(roles=>roles.join(" ")+" Analyze only. Do not change files, deploy or run commands. Cite evidence and mark unknowns. Goal — "+text);
}

// Spread work across machines first, then favor less occupied hosts and
// different tools. Input order breaks ties. Never invent a substitute tool.
export function balance(slots, count) {
  const selected = [];
  const remaining = new Map(slots.map(slot=>[slot.key,slot]));
  const loads = new Map(), tools = new Map();
  const score = slot => [
    loads.get(slot.host.device.id) || 0,
    slot.host.agents.sessions.size,
    tools.get(slot.tool) || 0,
    slot.host.agents.feed ? 0 : 1,
  ];
  while (selected.length < count && remaining.size) {
    const [first] = [...remaining.values()].sort((a,b)=>{
      const left=score(a), right=score(b);
      for (let i=0;i<left.length;i++) if (left[i]!==right[i]) return left[i]-right[i];
      return 0;
    });
    selected.push(first.key);
    remaining.delete(first.key);
    const id=first.host.device.id;
    loads.set(id,(loads.get(id)||0)+1);
    tools.set(first.tool,(tools.get(first.tool)||0)+1);
  }
  return selected;
}
