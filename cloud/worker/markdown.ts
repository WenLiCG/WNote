import { marked } from "marked";

// Keep these rules aligned with src/files/assets.rs. Preserve the filename
// spelling (including the extension), but compare its digest as lowercase.
const managed = /^assets\/(?:[0-7][0-9a-hjkmnp-tv-z]{25}\/)?([a-fA-F0-9]{64})(?:\.[0-9a-zA-Z]{1,24})?$/;

export function assetHash(path: string): string {
  const match = managed.exec(path);
  if (!match) throw new Error("invalid_path");
  return match[1]!.toLowerCase();
}

export function assetPaths(text: string): string[] {
  const paths = new Set<string>();
  if (!text.includes("assets") && !text.includes("&")) return [];
  const markdown = text.replace(/^\uFEFF?(-{3}|\+{3})[ \t]*\r?\n[\s\S]*?^\1[ \t]*(?:\r?\n|$)/m,
    (value, _delimiter, offset) => offset === 0 ? "" : value);
  marked.walkTokens(marked.lexer(markdown, {gfm: true}), token => {
    if (token.type !== "image" && token.type !== "link") return;
    const path = token.href.replace(/^\.\//, "");
    if (!path.startsWith("assets/")) return;
    assetHash(path);
    paths.add(path);
  });
  return [...paths].sort();
}
