import { describe, expect, it } from "vitest";
import { CHUNK, baseName, splitAttachments, uploadFile, withAttachments } from "./attach";
import { ChatBuilder, parseLine } from "./transcript";

describe("attachments in a message", () => {
  it("round-trips text and paths", () => {
    const paths = ["C:\\Temp\\deck-attachments-me\\u1\\report.pdf", "/tmp/deck-attachments-me/u2/data.csv"];
    const msg = withAttachments("look at these", paths);
    expect(splitAttachments(msg)).toEqual({ text: "look at these", files: paths });
    expect(splitAttachments(withAttachments("", paths))).toEqual({ text: "", files: paths });
    expect(withAttachments("plain", [])).toBe("plain");
  });
  it("leaves ordinary text alone", () => {
    for (const t of ["hello", "see [Attached files] inline", "x\n[Attached files]\nnot a list"]) expect(splitAttachments(t)).toEqual({ text: t, files: [] });
  });
  it("the chat shows files apart from the text", () => {
    const b = new ChatBuilder();
    const line = JSON.stringify({ type: "user", uuid: "u", timestamp: "2026-12-01T00:00:00Z", message: { role: "user", content: withAttachments("hi", ["/tmp/a/x.txt"]) } });
    b.push(parseLine(line));
    const it0 = b.state().items[0];
    expect(it0.kind === "user" && [it0.text, it0.files]).toEqual(["hi", ["/tmp/a/x.txt"]]);
  });
  it("baseName takes either separator", () => {
    expect(baseName("C:\\a\\b.txt")).toBe("b.txt");
    expect(baseName("/a/b.txt")).toBe("b.txt");
  });
});

describe("uploadFile", () => {
  it("sends the file in ordered chunks and returns the saved path", async () => {
    const bytes = new Uint8Array(CHUNK * 2 + 5);
    for (let i = 0; i < bytes.length; i++) bytes[i] = i % 251;
    const file = Object.assign(new Blob([bytes]), { name: "big.bin" });
    const got: Uint8Array[] = [];
    const calls: Record<string, unknown>[] = [];
    const path = await uploadFile(file, async (p) => {
      calls.push(p);
      got.push(new Uint8Array(Buffer.from(String(p.data), "base64")));
      return { path: "/srv/big.bin" };
    });
    expect(path).toBe("/srv/big.bin");
    expect(calls.map((c) => c.offset)).toEqual([0, CHUNK, CHUNK * 2]);
    expect(new Set(calls.map((c) => c.upload)).size).toBe(1);
    const joined = new Uint8Array(got.reduce((n, g) => n + g.length, 0));
    let at = 0;
    for (const g of got) { joined.set(g, at); at += g.length; }
    expect(Buffer.compare(Buffer.from(joined), Buffer.from(bytes))).toBe(0);
  });
  it("an empty file is one call", async () => {
    let n = 0;
    await uploadFile(Object.assign(new Blob([]), { name: "e" }), async () => { n++; return { path: "/e" }; });
    expect(n).toBe(1);
  });
});
