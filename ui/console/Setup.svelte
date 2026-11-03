<script lang="ts">
  // Premier lancement : créer un établissement, localement et sans compte
  // (SPEC.md, CONF-1, AUTO-1), ou rejoindre un établissement existant par
  // un code d'appairage (PAIR-2, PAIR-8).
  import { call } from './store.svelte';

  let mode: 'create' | 'join' = $state('create');
  let etabName = $state('');
  let teacher = $state('');
  let code = $state('');
  let address = $state('');
  let busy = $state(false);

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    busy = true;
    if (mode === 'create') await call('create_establishment', { etabName, teacher });
    else await call('join_establishment', { code, teacher, address: address.trim() || null });
    busy = false;
  }
</script>

<main>
  <form class="card" onsubmit={submit}>
    <h1><span class="mark" aria-hidden="true"></span>Bienvenue dans Surveo</h1>
    <div class="tabs" role="tablist" aria-label="Mise en place">
      <button type="button" role="tab" aria-selected={mode === 'create'} class:on={mode === 'create'} onclick={() => (mode = 'create')}>Créer un établissement</button>
      <button type="button" role="tab" aria-selected={mode === 'join'} class:on={mode === 'join'} onclick={() => (mode = 'join')}>Rejoindre un établissement</button>
    </div>
    {#if mode === 'create'}
      <p class="note">
        Cette console va créer votre établissement : une clé propre, créée sur ce poste, sans compte ni connexion à Internet.
        Les postes élèves que vous installerez ensuite n'obéiront qu'à elle.
      </p>
      <label class="field">
        Établissement
        <input bind:value={etabName} required placeholder="Lycée Jean Moulin, ou simplement votre nom" autocomplete="off" />
      </label>
    {:else}
      <p class="note">
        Demandez un code d'appairage à la personne qui administre Surveo dans l'établissement : sa console l'affiche
        pendant dix minutes. Cette console se joindra ensuite au relais de l'établissement.
      </p>
      <label class="field">
        Code d'appairage
        <input class="mono code" bind:value={code} required placeholder="K7QM-4TZP" autocomplete="off" spellcheck="false" maxlength="11" />
      </label>
    {/if}
    <label class="field">
      Votre nom
      <input bind:value={teacher} required placeholder="M. Durand" autocomplete="off" />
      <small>Les élèves le verront sur leur poste pendant la séance : « Ce poste est relié à la séance de … ».</small>
    </label>
    {#if mode === 'join'}
      <label class="field">
        Adresse du relais <span class="opt">(facultatif)</span>
        <input class="mono" bind:value={address} placeholder="192.168.1.20" autocomplete="off" spellcheck="false" />
        <small>Inutile sur le même réseau : la console le trouve seule. Sinon, l'adresse est affichée à côté du code.</small>
      </label>
    {/if}
    <div class="row">
      <button class="btn primary" disabled={busy}>
        {mode === 'create' ? "Créer l'établissement" : busy ? 'Appairage…' : "Rejoindre l'établissement"}
      </button>
    </div>
  </form>
</main>

<style>
  main { min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 16px; }
  .card {
    width: min(520px, 100%); background: var(--surface); border: 1px solid var(--line); border-radius: 14px;
    box-shadow: var(--shadow); padding: 22px; display: flex; flex-direction: column; gap: 14px;
  }
  h1 { margin: 0; font-size: 21px; display: flex; align-items: center; gap: 10px; }
  .mark { width: 22px; height: 22px; border-radius: 6px; background: var(--accent); }
  p { margin: 0; }
  .tabs { display: flex; gap: 4px; background: var(--surface-2); border: 1px solid var(--line); border-radius: 10px; padding: 3px; }
  .tabs button {
    flex: 1; border: 0; background: transparent; color: var(--muted); font: inherit; font-size: 14px; font-weight: 700;
    padding: 7px 10px; border-radius: 8px; cursor: pointer;
  }
  .tabs button.on { background: var(--surface); color: var(--ink); box-shadow: var(--shadow); }
  .code { font-size: 18px; letter-spacing: 0.08em; text-transform: uppercase; }
  .opt { color: var(--muted); font-weight: 400; }
  .row { display: flex; justify-content: flex-end; }
</style>
