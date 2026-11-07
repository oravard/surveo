<script lang="ts">
  // Message de l'enseignant au premier plan (SPEC.md, MSG-2, AGENT-4),
  // avec son nom ; l'élève le referme d'un geste. Il peut renvoyer à un
  // fichier distribué, que l'élève ouvre d'ici (MSG-3).
  import { invoke } from '@tauri-apps/api/core';
  import Icon from '$shared/Icon.svelte';
  import { hhmm } from '$shared/time';
  import { comm } from './comm.svelte';

  const messages = $derived(comm.v?.messages ?? []);
  const m = $derived(messages[0] ?? null);
  let error = $state('');

  async function open(id: string | null) {
    error = '';
    try {
      await invoke('open_received', { id });
    } catch (e) {
      error = String(e);
    }
  }
</script>

{#if m}
  <div class="card" role="alertdialog" aria-labelledby="msg-title" aria-describedby="msg-text" data-tauri-drag-region>
    <h1 id="msg-title" data-tauri-drag-region><Icon name="msg" size={18} />Message de {m.author ?? comm.v?.teacher}<small class="mono">{hhmm(m.at_ms)}</small></h1>
    <p id="msg-text">{m.text}</p>
    {#if m.file}
      <div class="file">
        <Icon name="file" size={16} /><span class="grow">{m.file.name}</span>
        <button type="button" class="btn" onclick={() => open(m.file!.id)}>Ouvrir le fichier</button>
        <button type="button" class="btn ghost" onclick={() => open(null)}><Icon name="folder" size={15} />Dossier</button>
      </div>
      {#if error}<p class="warn">{error}</p>{/if}
    {/if}
    <div class="foot">
      {#if messages.length > 1}<span class="note">{messages.length - 1} autre{messages.length > 2 ? 's' : ''} message{messages.length > 2 ? 's' : ''} ensuite</span>{/if}
      <button type="button" class="btn primary" onclick={() => invoke('dismiss_message', { id: m.id })}>J'ai compris</button>
    </div>
  </div>
{/if}

<style>
  :global(body[data-window='message']) { overflow: auto; }
  .card { min-height: 100vh; padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; border: 2px solid var(--accent); border-radius: 12px; }
  h1 { margin: 0; font-size: 16px; display: flex; align-items: center; gap: 8px; color: var(--accent); }
  h1 small { margin-left: auto; color: var(--muted); font-weight: 400; font-size: 13px; }
  p { margin: 0; font-size: 17px; line-height: 1.45; white-space: pre-wrap; overflow-wrap: anywhere; }
  .file { display: flex; align-items: center; gap: 8px; border: 1px solid var(--line); border-radius: 8px; padding: 6px 6px 6px 10px; font-size: 14px; }
  .grow { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .warn { color: var(--late); font-size: 14px; }
  .foot { margin-top: auto; display: flex; align-items: center; justify-content: flex-end; gap: 10px; }
</style>
