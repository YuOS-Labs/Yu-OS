import { expect, test } from "bun:test";
import { applyFrame, markToolsUnconfirmed } from "../src/lib/chat-presentation";
import type { ChatMessage } from "../src/lib/chat-history";

function message(): ChatMessage {
  return { id: "answer", role: "assistant", text: "", attachments: [], tools: [], reasoning: [], warnings: [], status: "streaming" };
}

test("provider announcements prepare; runtime dispatch runs; detach does not invent completion", () => {
  const msg = message();
  applyFrame(msg, "tool_use_start", { id: "tool-1", name: "observe" });
  expect(msg.tools[0].phase).toBe("preparing");
  applyFrame(msg, "tool_use", { id: "tool-1", name: "observe" });
  expect(msg.tools[0].phase).toBe("preparing");
  applyFrame(msg, "tool_start", { id: "tool-1", name: "observe" });
  expect(msg.tools[0].phase).toBe("running");
  markToolsUnconfirmed(msg);
  expect(msg.tools[0].phase).toBe("unconfirmed");
  expect(msg.tools[0].finished).toBe(false);
  applyFrame(msg, "tool_result", { id: "tool-1", name: "observe", ok: false });
  expect(msg.tools[0].phase).toBe("failed");
  applyFrame(msg, "done", {});
  expect(msg.tools[0].phase).toBe("failed");
});

test("missing tool outcomes stay visibly unconfirmed", () => {
  const msg = message();
  applyFrame(msg, "tool_result", { id: "tool-1", name: "observe", output: "PRIVATE_BODY" });
  expect(msg.tools[0].phase).toBe("unconfirmed");
  expect(msg.warnings).toContain("Tool result omitted its confirmed outcome.");
  expect(JSON.stringify(msg)).not.toContain("PRIVATE_BODY");
  expect(msg.warnings.length).toBe(1);
});
