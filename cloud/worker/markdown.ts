import { Marked } from "marked";

// Keep these rules aligned with src/files/assets.rs. Preserve the filename
// spelling (including the extension), but compare its digest as lowercase.
const managed = /^assets\/(?:[0-7][0-9a-hjkmnp-tv-z]{25}\/)?([a-fA-F0-9]{64})(?:\.[0-9a-zA-Z]{1,24})?$/;

export function assetHash(path: string): string {
  const match = managed.exec(path);
  if (!match) throw new Error("invalid_path");
  return match[1]!.toLowerCase();
}

// Match the top-level metadata blocks recognized by pulldown-cmark in
// src/files/assets.rs. In particular, a blank first line leaves the block
// visible as ordinary Markdown. Code blocks and quotes keep their own rules.
const markdown = new Marked({
  gfm: true,
  extensions: [{
    name: "metadata", level: "block",
    tokenizer(src) {
      if (!this.lexer.state.top || this.lexer.state.inBlockquote) return;
      const opening = /^(---|\+{3})[ \t]*\n(?![ \t]*\n)/.exec(src);
      if (!opening) return;
      const closing = (opening[1] === "---" ? /\n(?:---|\.\.\.) *(?:\n|$)/ : /\n\+{3} *(?:\n|$)/).exec(src);
      if (!closing || closing.index < opening[0].length) return;
      return {type:"metadata",raw:src.slice(0,closing.index + closing[0].length)};
    }
  }]
});

// Marked leaves character references in href. Decode only entities that
// can contribute ASCII characters to a managed filename or its prefix.
function decodePath(href: string) {
  return href.replace(/&(?:#([0-9]{1,7})|#[xX]([\da-fA-F]{1,6})|sol|period|fjlig);/g,
    (entity, decimal, hex) => {
      if (entity === "&sol;") return "/";
      if (entity === "&period;") return ".";
      if (entity === "&fjlig;") return "fj";
      const value = decimal ? Number(decimal) : parseInt(hex,16);
      return value < 128 ? String.fromCharCode(value) : entity;
    });
}

export function assetPaths(text: string): string[] {
  const paths = new Set<string>();
  // Local paths require a link/image label (including reference-style
  // links). Markdown autolinks without a label require a scheme or email.
  if (!text.includes("[") || (!text.includes("assets") && !text.includes("&"))) return [];
  // Marked treats bare CR as a newline and unescapes backslashes in URLs.
  // A literal escaped ampersand must not turn into a character reference.
  text = text.replace(/\r(?!\n)/g, " ");
  const raw = text.includes("\\&") ? text.replace(/\\\\|\\&/g,m=>m==="\\&" ? "&amp;" : m) : text;
  markdown.walkTokens(markdown.lexer(raw), token => {
    if (token.type !== "image" && token.type !== "link") return;
    const path = decodePath(token.href).replace(/^\.\//, "");
    if (!path.startsWith("assets/")) return;
    assetHash(path);
    paths.add(path);
  });
  return [...paths].sort();
}
