/** The little Markdown that TERMS.md, PRIVACY.md and CHANGELOG.md use: "## " headings, "- " lists,
    paragraphs, **bold**, `code` and links, which are written out because this window opens no web pages. */
export function blocks(text) {
  const spans = (t) =>
    t
      .replace(/\s*\n\s*/g, ' ')
      .replace(/\[([^\]]+)\]\(([^)]+)\)/g, '$1 ($2)')
      .replace(/`/g, '')
      .split('**')
      .map((s, i) => ({ s, bold: i % 2 === 1 }));
  return text
    .replace(/\r/g, '')
    .split(/\n{2,}/)
    .filter((b) => b.trim() && !b.startsWith('# '))
    .map((b) =>
      b.startsWith('## ')
        ? { h: b.slice(3).trim() }
        : b.trim().startsWith('- ')
          ? { li: b.trim().slice(2).split(/\n- /).map(spans) }
          : { p: spans(b.trim()) },
    );
}

/** The changelog's entries for `current` and everything after `seen`, newest first. Without `seen` (or if
    it isn't in there): only `current`. */
export function newSince(changelog, current, seen) {
  const entries = changelog
    .replace(/\r/g, '')
    .split(/^## /m)
    .slice(1)
    .map((e) => ({ version: e.slice(0, e.indexOf('\n')).trim(), text: `## ${e.trim()}` }));
  const from = entries.findIndex((e) => e.version === current);
  if (from < 0) return [];
  const to = entries.findIndex((e) => e.version === seen);
  return entries.slice(from, to > from ? to : from + 1);
}
