import { test } from "node:test";
import assert from "node:assert/strict";
import { DesktopPanel } from "../../web/desktop.js";
import { Channel, Kind } from "../../web/protocol.js";

function viewer() {
  const messages = [];
  const panel = Object.assign(Object.create(DesktopPanel.prototype), {
    visible:true, background:false, activeIdx:2, gotFrame:true,
    session:{ready:true, send:(...args) => messages.push(args)},
    releaseAll() { messages.push("release"); },
    overlay:{classList:{remove(){}}},
  });
  return {panel, messages};
}

test("background stops once and resumes the selected display from a fresh frame", () => {
  const {panel, messages} = viewer();
  panel.setBackground(true);
  panel.setBackground(true);
  panel.startStream();
  assert.equal(panel.active, false);
  assert.deepEqual(messages, ["release", [Channel.Screen, Kind.STREAM_STOP, {}]]);
  panel.setBackground(false);
  panel.setBackground(false);
  assert.equal(panel.gotFrame, false);
  assert.equal(messages.length, 3);
  assert.deepEqual(messages[2], [Channel.Screen, Kind.SELECT_DISPLAY, {display_idx:2}]);
});

test("visibility changes never start an inactive or disconnected desktop", () => {
  const {panel, messages} = viewer();
  panel.visible = false;
  panel.setBackground(true);
  panel.setBackground(false);
  assert.deepEqual(messages, []);
  panel.visible = true;
  panel.session.ready = false;
  panel.setBackground(true);
  panel.setBackground(false);
  assert.deepEqual(messages, ["release"]);
});
