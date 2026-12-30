/**
 * The one place where Markdown becomes HTML: what an agent wrote, a file of a repository, a persona. Whoever
 * wrote it may only fill its own block: no styles and no classes of the window, nothing that covers it, no form
 * and no link that App's click handler does not see. Scripts are cut by DOMPurify and by the CSP.
 */
import { marked } from "marked";
import DOMPurify from "dompurify";

// Claude writes with single newlines and space-indented bullets (it renders for a
// terminal), so a newline is a line break and indentation is kept (pre-wrap).
marked.setOptions({ gfm: true, breaks: true });

const ALLOWED = {
  USE_PROFILES: { html: true },
  FORBID_TAGS: ["style", "form", "button", "textarea", "select", "map", "area", "dialog"],
  FORBID_ATTR: ["style", "popover"],
};
// Of the classes only a code block's language stays. (Without a DOM, in the unit tests, there is nothing to hook into.)
if (DOMPurify.isSupported) DOMPurify.addHook("uponSanitizeAttribute", (_, a) => {
  if (a.attrName !== "class") return;
  a.attrValue = a.attrValue.split(/\s+/).filter((c) => /^language-/.test(c)).join(" ");
  a.keepAttr = !!a.attrValue;
});

export const md = (text: string): string => DOMPurify.sanitize(marked.parse(text, { async: false }) as string, ALLOWED);
