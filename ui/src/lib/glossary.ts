import { invoke } from '@tauri-apps/api/core';

export interface GlossaryTerm {
  id: string;
  term: string;
  term_lang: string;
  aliases: string[];
  translations: Record<string, string>;
  note: string | null;
}
export interface GlossaryApi {
  list(): Promise<GlossaryTerm[]>;
  upsert(input: GlossaryTerm): Promise<GlossaryTerm>;
  delete(id: string): Promise<void>;
}
export const tauriGlossaryApi: GlossaryApi = {
  list: () => invoke('glossary_list'),
  upsert: (input) => invoke('glossary_upsert', { input }),
  delete: (id) => invoke('glossary_delete', { id }),
};
