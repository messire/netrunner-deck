import { describe, expect, it } from "vitest";
import { pathKey, shortPaths, withOpen } from "./paths";

const oneFolder = (...paths: string[]) => expect(new Set(paths.map(pathKey)).size, paths.join(" = ")).toBe(1);
const apart = (...paths: string[]) => expect(new Set(paths.map(pathKey)).size, paths.join(" ≠ ")).toBe(paths.length);

describe("which paths are one folder", () => {
  it("a drive's: however it is written", () => oneFolder("C:\\Temp\\Atlas", "C:/Temp/Atlas/", "c:\\temp\\\\atlas\\", "\\\\?\\C:\\Temp\\Atlas", "//?/C:/Temp/Atlas"));
  it("a share's: with either separator and any prefix", () =>
    oneFolder("\\\\files\\Work\\Atlas", "//files/work/atlas", "\\\\?\\UNC\\files\\Work\\Atlas", "UNC/files/Work/Atlas", "//files/Work//Atlas/"));
  it("a share is not a folder of the same names at the root", () => apart("//files/work/atlas", "/files/work/atlas", "c:/files/work/atlas"));
  it("elsewhere the letter case counts", () => apart("/work/App", "/work/app"));
  it("elsewhere a backslash is a character of a name", () => apart("/work/a\\b", "/work/a/b", "/work/a\\B"));
  it("elsewhere, too, a slash more says nothing, and the root stays one", () => {
    oneFolder("/work/app", "/work//app/", "///work/app//");
    expect([pathKey("/"), pathKey("//")]).toEqual(["/", "/"]);
  });
  it("what tells no system is taken as it is", () => {
    apart("App", "app", "~/App", "~/app", "");
    expect(pathKey("work\\App")).toBe("work\\App");
  });
});

describe("the folders to pick from", () => {
  const folders = (...roots: string[]) => roots.map((root) => ({ name: "x", root }));
  const free = (roots: string[], checkouts: string[]) => withOpen(folders(...roots), checkouts).filter((r) => !r.open).map((r) => r.root);
  it("App is open, and app is still offered where these are two folders", () => {
    expect(free(["/work/App", "/work/app"], ["/work/App"])).toEqual(["/work/app"]);
    expect(free(["/work/App", "/work/app"], ["/work/app/"])).toEqual(["/work/App"]);
  });
  it("on Windows an open one is not offered again in another spelling", () => {
    expect(free(["C:/Work/App", "C:/Work/Other"], ["\\\\?\\c:\\work\\app"])).toEqual(["C:/Work/Other"]);
    expect(free(["//files/Work/App"], ["\\\\files\\Work\\App"])).toEqual([]);
  });
});

describe("paths in a line", () => {
  it("a long path loses its middle, never its last name; short ones and addresses stay", () => {
    expect(shortPaths("node /home/me/a-long-folder/scripts/build-every-system.mjs --all")).toBe("node /home/…/build-every-system.mjs --all");
    expect(shortPaths("/home/me/app/build/old/compiler: it is gone")).toBe("/home/…/compiler: it is gone");
    expect(shortPaths('run "C:\\Work\\a-long-folder\\another\\build.cmd"')).toBe('run "C:\\Work\\…\\build.cmd"');
    for (const same of ["cat /etc/app/a/b.conf", "open https://example.invalid/a-long-folder/another/page.html", "no path at all"]) expect(shortPaths(same)).toBe(same);
  });
});
