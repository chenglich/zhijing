export type Mention = { kind: 'library'; id: number } | { kind: 'document'; id: number } | { kind: 'folder'; root_id: number; relative_path: string }
export type MentionOption = Mention & { label: string }
export interface Session { id: string; title: string; revision: number; created_at: string; updated_at: string }
export interface ModelConfig { revision: number; enabled: boolean; endpoint: string; model: string; status: 'unchecked' | 'ready' | 'unavailable' | 'unsupported'; context_length: number | null; capabilities: string[]; error: string | null }
export interface Message { id: string; role: 'user' | 'assistant'; body: string; run_id: string | null; mentions: Mention[]; created_at: string }
export interface Run { id: string; state: 'queued' | 'running' | 'cancelling' | 'completed' | 'cancelled' | 'failed' | 'interrupted'; purpose: 'answer' | 'compact'; error_code: string | null; error_message: string | null; user_message_id: string | null; assistant_message_id: string | null; retry_of: string | null; cursor: number; usage: { prompt_tokens: number; completion_tokens: number; context_length: number | null } | null }
export interface Tool { id: string; run_id: string; name: string; input: unknown; result: unknown; status: 'running' | 'completed' | 'failed' }
export interface ReadEvidence { id: string; run_id: string; document_id: number; title: string; revision: number; start_line: number; end_line: number; citation_key: string }
export interface Citation { id: string; run_id: string; message_id: string; read_id: string; key: string; title: string; document_id: number; start_line: number; end_line: number }
export interface Compaction { id: string; through: number; summary: string; created_at: string }
export interface Snapshot { session: Session; messages: Message[]; runs: Run[]; tools: Tool[]; reads: ReadEvidence[]; citations: Citation[]; compactions: Compaction[] }
export interface EventPage { events: { seq: number; kind: string; data: unknown }[]; next_cursor: number; has_more: boolean; terminal: boolean }
export interface Accepted { session_id: string; run_id: string; user_message_id: string; assistant_message_id: string; cursor: number; session_revision: number }
export const isActiveRun = (run: Run) => run.state === 'queued' || run.state === 'running' || run.state === 'cancelling'
export const mentionKey = (m: Mention) => m.kind === 'folder' ? `folder:${m.root_id}:${m.relative_path}` : `${m.kind}:${m.id}`
export const mentionLabel = (m: Mention) => m.kind === 'folder' ? m.relative_path : `${m.kind === 'library' ? '库' : '文档'} #${m.id}`
