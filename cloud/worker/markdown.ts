import { Marked } from "marked";

// Keep these rules aligned with src/files/assets.rs. Preserve the filename
// spelling (including the extension), but compare its digest as lowercase.
const managed = /^assets\/(?:[0-7][0-9a-hjkmnp-tv-z]{25}\/)?([a-fA-F0-9]{64})(?:\.[0-9a-zA-Z]{1,24})?$/;

export function assetHash(path: string): string {
  const match = managed.exec(path);
  if (!match) throw new Error("invalid_path");
  return match[1]!.toLowerCase();
}

// Keep ordinary Markdown destinations out of the object manifest. A path in
// a managed namespace or a traversal must never fall back to an ordinary URL.
function isManaged(path: string): boolean {
  if (managed.test(path)) return true;
  const rest = path.slice("assets/".length);
  const plain = decodeURIComponent(rest.replace(/%(?![\da-f]{2})/gi, "%25"));
  if (/%2f/i.test(rest) || /[\\:\x00-\x1f\x7f-\x9f]/.test(plain)
      || plain.split("/").some(part => !part || /[. ]$/.test(part))
      || /^[0-7][0-9a-hjkmnp-tv-z]{25}\//i.test(plain)
      || /^[\da-f]{64}/i.test(plain.slice(plain.lastIndexOf("/") + 1))) {
    throw new Error("invalid_path");
  }
  return false;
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

// Only decode once. In particular, &amp;sol; is the literal text &sol;.
const entities: Record<string,string> = {
  sol:"/", period:".", fjlig:"fj", bsol:"\\", colon:":", percnt:"%", Tab:"\t", NewLine:"\n", amp:"&", AMP:"&"
};
function decodePath(href: string) {
  return href.replace(/&(?:#([0-9]{1,7})|#[xX]([\da-fA-F]{1,6})|(sol|period|fjlig|bsol|colon|percnt|Tab|NewLine|amp|AMP));/g,
    (entity, decimal, hex, name) => {
      if (name) return entities[name]!;
      const value = decimal ? Number(decimal) : parseInt(hex,16);
      return value > 0 && value < 160 ? String.fromCharCode(value) : entity;
    });
}

export function assetPaths(text: string, ordinary?:()=>void): string[] {
  const paths = new Set<string>();
  // Local paths require a link/image label (including reference-style
  // links). Markdown autolinks without a label require a scheme or email.
  // Only numeric entities can spell part of the word "assets". The named
  // slash and period entities still work after that literal prefix.
  if (!text.includes("[") || (!text.includes("assets") && !text.includes("&#"))) return [];
  // Marked treats bare CR as a newline and unescapes backslashes in URLs.
  // A literal escaped ampersand must not turn into a character reference.
  text = text.replace(/\r(?!\n)/g, " ");
  const raw = text.includes("\\&") ? text.replace(/\\\\|\\&/g,m=>m==="\\&" ? "&amp;" : m) : text;
  markdown.walkTokens(markdown.lexer(raw), token => {
    if (token.type !== "image" && token.type !== "link") return;
    const path = decodePath(token.href).replace(/^\.\//, "");
    if (!path.startsWith("assets/")) return;
    if (isManaged(path)) paths.add(path);
    else ordinary?.();
  });
  return [...paths].sort();
}
