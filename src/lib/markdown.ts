import type { JSONContent } from '@tiptap/react';
import { marked } from 'marked';

marked.setOptions({
  gfm: true,
  breaks: false,
});

/**
 * Convert plain GFM Markdown into TipTap-compatible HTML,
 * preserving interactive task lists (- [ ] / - [x]).
 */
export function markdownToHtml(markdown: string): string {
  const trimmed = markdown.trim();
  if (!trimmed) return '<p></p>';

  const rawHtml = marked.parse(markdown, { async: false }) as string;
  const parser = new DOMParser();
  const doc = parser.parseFromString(rawHtml, 'text/html');

  const lists = Array.from(doc.querySelectorAll('ul'));
  for (const ul of lists) {
    const items = Array.from(ul.children).filter(
      (el): el is HTMLLIElement => el.tagName === 'LI',
    );
    const hasCheckbox = items.some((li) => findLeadingCheckbox(li) !== null);
    if (!hasCheckbox) continue;

    ul.setAttribute('data-type', 'taskList');
    for (const li of items) {
      const cb = findLeadingCheckbox(li);
      if (!cb) continue;
      const checked = cb.hasAttribute('checked');
      cb.remove();

      const firstChild = li.firstChild;
      if (firstChild && firstChild.nodeType === Node.TEXT_NODE && firstChild.textContent) {
        firstChild.textContent = firstChild.textContent.replace(/^\s+/, '');
      } else if (
        firstChild &&
        firstChild.nodeType === Node.ELEMENT_NODE &&
        (firstChild as HTMLElement).tagName === 'P'
      ) {
        const pFirst = firstChild.firstChild;
        if (pFirst && pFirst.nodeType === Node.TEXT_NODE && pFirst.textContent) {
          pFirst.textContent = pFirst.textContent.replace(/^\s+/, '');
        }
      }

      li.setAttribute('data-type', 'taskItem');
      li.setAttribute('data-checked', checked ? 'true' : 'false');

      const wrapper = doc.createElement('div');
      const hasBlockChild = Array.from(li.children).some((c) =>
        ['P', 'UL', 'OL', 'PRE', 'BLOCKQUOTE'].includes(c.tagName),
      );
      if (hasBlockChild) {
        while (li.firstChild) {
          wrapper.appendChild(li.firstChild);
        }
      } else {
        const p = doc.createElement('p');
        while (li.firstChild) {
          p.appendChild(li.firstChild);
        }
        wrapper.appendChild(p);
      }

      const label = doc.createElement('label');
      const input = doc.createElement('input');
      input.type = 'checkbox';
      if (checked) input.setAttribute('checked', 'checked');
      const span = doc.createElement('span');
      label.appendChild(input);
      label.appendChild(span);

      li.appendChild(label);
      li.appendChild(wrapper);
    }
  }

  return doc.body.innerHTML;
}

function findLeadingCheckbox(li: HTMLLIElement): HTMLInputElement | null {
  const direct = li.querySelector(':scope > input[type="checkbox"]');
  if (direct instanceof HTMLInputElement) return direct;
  const inPara = li.querySelector(':scope > p > input[type="checkbox"]');
  if (inPara instanceof HTMLInputElement) return inPara;
  return null;
}

/**
 * Losslessly serialize TipTap ProseMirror JSON document back into crisp GFM Markdown.
 */
export function tiptapJsonToMarkdown(doc: JSONContent): string {
  const blocks = (doc.content ?? [])
    .map((node) => serializeBlock(node, 0))
    .filter((chunk) => chunk !== null) as string[];

  const joined = blocks.join('\n\n').replace(/\n{3,}/g, '\n\n').trimEnd();
  return joined ? `${joined}\n` : '';
}

function serializeBlock(node: JSONContent, indent: number): string | null {
  const pad = '  '.repeat(indent);

  switch (node.type) {
    case 'heading': {
      const level = Math.min(6, Math.max(1, Number(node.attrs?.level ?? 1)));
      const text = serializeInline(node.content);
      return `${'#'.repeat(level)} ${text}`.trimEnd();
    }
    case 'paragraph': {
      return serializeInline(node.content);
    }
    case 'bulletList': {
      return (node.content ?? [])
        .map((item) => serializeListItem(item, indent, '- '))
        .join('\n');
    }
    case 'orderedList': {
      const start = Number(node.attrs?.start ?? 1);
      return (node.content ?? [])
        .map((item, idx) => serializeListItem(item, indent, `${start + idx}. `))
        .join('\n');
    }
    case 'taskList': {
      return (node.content ?? [])
        .map((item) => {
          const checked = Boolean(item.attrs?.checked);
          return serializeListItem(item, indent, checked ? '- [x] ' : '- [ ] ');
        })
        .join('\n');
    }
    case 'blockquote': {
      const inner = (node.content ?? [])
        .map((child) => serializeBlock(child, 0) ?? '')
        .join('\n\n');
      return inner
        .split('\n')
        .map((line) => (line ? `${pad}> ${line}` : `${pad}>`))
        .join('\n');
    }
    case 'codeBlock': {
      const lang =
        typeof node.attrs?.language === 'string'
          ? node.attrs.language.replace(/`+/g, '').trim()
          : '';
      const code = (node.content ?? []).map((c) => c.text ?? '').join('');
      const fenceLen = Math.max(3, maxConsecutiveBackticks(code) + 1);
      const fence = '`'.repeat(fenceLen);
      return `${fence}${lang}\n${code}\n${fence}`;
    }
    case 'horizontalRule': {
      return '---';
    }
    default:
      if (node.content) {
        return serializeInline(node.content);
      }
      return null;
  }
}

function serializeListItem(item: JSONContent, indent: number, prefix: string): string {
  const pad = '  '.repeat(indent);
  const children = item.content ?? [];
  if (children.length === 0) return `${pad}${prefix}`;

  const lines: string[] = [];
  children.forEach((child, index) => {
    if (child.type === 'paragraph') {
      const text = serializeInline(child.content);
      if (index === 0) {
        lines.push(`${pad}${prefix}${text}`);
      } else {
        lines.push(`${pad}  ${text}`);
      }
    } else if (
      child.type === 'bulletList' ||
      child.type === 'orderedList' ||
      child.type === 'taskList'
    ) {
      const nested = serializeBlock(child, indent + 1);
      if (nested) lines.push(nested);
    } else {
      const block = serializeBlock(child, indent + 1);
      if (block) {
        lines.push(index === 0 ? `${pad}${prefix}${block.trimStart()}` : block);
      }
    }
  });
  return lines.join('\n');
}

function serializeInline(nodes?: JSONContent[]): string {
  if (!nodes || nodes.length === 0) return '';
  return nodes
    .map((node) => {
      if (node.type === 'hardBreak') return '  \n';
      if (node.type !== 'text') return serializeInline(node.content);

      let text = node.text ?? '';
      const marks = node.marks ?? [];
      for (const mark of marks) {
        switch (mark.type) {
          case 'code':
            text = serializeInlineCode(text);
            break;
          case 'bold':
            text = `**${text}**`;
            break;
          case 'italic':
            text = `*${text}*`;
            break;
          case 'strike':
            text = `~~${text}~~`;
            break;
          case 'link': {
            const href = typeof mark.attrs?.href === 'string' ? mark.attrs.href : '';
            if (href) text = `[${text}](${href})`;
            break;
          }
          default:
            break;
        }
      }
      return text;
    })
    .join('');
}

function maxConsecutiveBackticks(input: string): number {
  let maxRun = 0;
  let run = 0;
  for (let i = 0; i < input.length; i++) {
    if (input.charCodeAt(i) === 96 /* '`' */) {
      run += 1;
      if (run > maxRun) maxRun = run;
    } else {
      run = 0;
    }
  }
  return maxRun;
}

function serializeInlineCode(text: string): string {
  const delimLen = maxConsecutiveBackticks(text) + 1;
  const delim = '`'.repeat(delimLen);
  const startsOrEndsWithBacktick = text.startsWith('`') || text.endsWith('`');
  const startsAndEndsWithSpace =
    text.length > 0 && text.startsWith(' ') && text.endsWith(' ') && !/^ +$/.test(text);
  if (startsOrEndsWithBacktick || startsAndEndsWithSpace) {
    return `${delim} ${text} ${delim}`;
  }
  return `${delim}${text}${delim}`;
}

const MAX_TITLE_CHARS = 36;
const MIN_CLAUSE_BREAK_CHARS = 10;
const MIN_WORD_BOUNDARY_CHARS = 14;
const TRAILING_STOPWORDS = new Set([
  'a', 'an', 'and', 'at', 'by', 'for', 'from', 'in', 'of', 'on', 'or', 'the', 'to', 'with',
]);

function trimTrailingTitlePunct(s: string): string {
  return s.replace(/[\s,;:\-—–/|([]+$/g, '');
}

/**
 * Shorten long first-line prose into a slim, natural title at a clause or word boundary.
 * Mirrors Rust `engram_core::frontmatter::compact_title`.
 */
export function compactTitle(input: string, maxChars = MAX_TITLE_CHARS): string {
  const chars = Array.from(input);
  if (chars.length <= maxChars) return input;

  const window = chars.slice(0, maxChars).join('');
  const delimiters = [' — ', ' – ', ' - ', ' | ', ': ', '. ', '? ', '! '];
  let bestClauseEnd: number | null = null;

  for (const delim of delimiters) {
    const idx = window.indexOf(delim);
    if (idx !== -1) {
      const charIdx = Array.from(window.slice(0, idx)).length;
      if (charIdx >= MIN_CLAUSE_BREAK_CHARS) {
        bestClauseEnd = bestClauseEnd === null ? charIdx : Math.min(bestClauseEnd, charIdx);
      }
    }
  }

  if (bestClauseEnd !== null) {
    const trimmed = trimTrailingTitlePunct(chars.slice(0, bestClauseEnd).join(''));
    if (trimmed) return trimmed;
  }

  const budget = Math.max(1, maxChars - 1);
  let cut = budget;
  for (let i = Math.min(budget, chars.length - 1); i >= 0; i--) {
    if (/\s/.test(chars[i])) {
      if (i >= MIN_WORD_BOUNDARY_CHARS) cut = i;
      break;
    }
  }

  let phrase = trimTrailingTitlePunct(chars.slice(0, cut).join(''));
  while (true) {
    const lastSpace = phrase.lastIndexOf(' ');
    if (lastSpace === -1) break;
    const head = phrase.slice(0, lastSpace);
    const tail = phrase.slice(lastSpace + 1).toLowerCase();
    if (TRAILING_STOPWORDS.has(tail) && Array.from(head).length >= MIN_WORD_BOUNDARY_CHARS) {
      phrase = trimTrailingTitlePunct(head);
    } else {
      break;
    }
  }

  return `${phrase}…`;
}

/**
 * Mirror of Rust engram-core first-line deterministic title derivation
 * for instant zero-lag header display while typing.
 */
export function deriveTitleFromMarkdown(body: string): string {
  for (const rawLine of body.split('\n')) {
    const trimmed = rawLine.trim();
    if (!trimmed) continue;
    let s = trimmed.replace(/^#+\s*/, '');
    s = s.replace(/^([-*]\s+\[[ xX]\]\s+|[-*]\s+|>\s+)/, '');
    const cleaned = s
      .replace(/(\*\*|__|`|~~)/g, '')
      .replace(/\s+/g, ' ')
      .trim();
    if (cleaned) {
      return compactTitle(cleaned, MAX_TITLE_CHARS);
    }
  }
  return 'Untitled';
}
