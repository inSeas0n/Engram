import React, { useEffect, useRef } from 'react';
import { EditorContent, useEditor } from '@tiptap/react';
import StarterKit from '@tiptap/starter-kit';
import TaskList from '@tiptap/extension-task-list';
import TaskItem from '@tiptap/extension-task-item';
import Placeholder from '@tiptap/extension-placeholder';
import Typography from '@tiptap/extension-typography';
import Link from '@tiptap/extension-link';
import { markdownToHtml, tiptapJsonToMarkdown } from '../lib/markdown';

interface MarkdownEditorProps {
  noteId: string;
  revision: number;
  initialMarkdown: string;
  focusNonce: number;
  onChangeMarkdown: (markdown: string) => void;
}

export const MarkdownEditor: React.FC<MarkdownEditorProps> = ({
  noteId,
  revision,
  initialMarkdown,
  focusNonce,
  onChangeMarkdown,
}) => {
  const onChangeRef = useRef(onChangeMarkdown);
  onChangeRef.current = onChangeMarkdown;
  const syncingRef = useRef(false);

  const editor = useEditor({
    extensions: [
      StarterKit.configure({
        heading: { levels: [1, 2, 3] },
      }),
      TaskList,
      TaskItem.configure({ nested: true }),
      Placeholder.configure({
        placeholder: 'Write a thought, constraint, or - [ ] checklist…',
      }),
      Typography,
      Link.configure({
        openOnClick: false,
        autolink: true,
      }),
    ],
    content: markdownToHtml(initialMarkdown),
    onUpdate: ({ editor: ed }) => {
      if (syncingRef.current) return;
      const md = tiptapJsonToMarkdown(ed.getJSON());
      onChangeRef.current(md);
    },
  });

  useEffect(() => {
    if (!editor) return;
    const html = markdownToHtml(initialMarkdown);
    syncingRef.current = true;
    editor.commands.setContent(html, false);
    syncingRef.current = false;
  }, [editor, noteId, revision]);

  useEffect(() => {
    if (!editor || focusNonce === 0) return;
    requestAnimationFrame(() => {
      editor.commands.focus('end');
    });
  }, [editor, focusNonce]);

  return (
    <div
      className="note-canvas flex-1 cursor-text"
      onClick={(e) => {
        if (editor && e.target === e.currentTarget) {
          editor.commands.focus('end');
        }
      }}
    >
      <EditorContent editor={editor} />
    </div>
  );
};
