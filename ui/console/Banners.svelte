<script lang="ts">
  // Bandeaux des restrictions posées sur toute la salle (SPEC.md, ERGO-4) :
  // elles se lisent d'un coup d'œil et se lèvent d'un geste (MAIT-2). La
  // diffusion d'écran en cours aussi (DIFF-5). Une console jointe les lit
  // sans les lever, et apprend que la responsable n'est plus connectée
  // (MULTI-8, MULTI-11).
  import Icon from '$shared/Icon.svelte';
  import type { WebPolicy } from '$shared/bindings/WebPolicy';
  import { hhmm } from '$shared/time';
  import { ui, call, guest } from './store.svelte';

  const sitesText = (sites: string[]) =>
    sites.length === 0 ? 'aucun site autorisé' : sites.length <= 3 ? `seuls ${sites.join(', ')}` : `${sites.length} sites autorisés`;

  const session = $derived(ui.view!.session);
  const lost = $derived(session?.lead?.online === false);
  const any = $derived(
    session !== null &&
      (lost || session.exam !== null || session.pause_all !== null || session.web_all !== null || session.apps_all.length > 0 || session.cast !== null),
  );
  const lead = $derived(!guest());

  function webText(p: WebPolicy): string {
    if (p.t === 'all') return 'tout bloquer';
    const n = p.sites.length;
    const list = n <= 3 ? p.sites.join(', ') : `${p.sites.slice(0, 3).join(', ')}…`;
    return `${p.t === 'allow' ? 'seuls sont accessibles' : 'sont bloqués'} ${list}`;
  }
</script>

{#if session && any}
  <div class="banners">
    {#if lost}
      <div class="banner exam" role="status">
        <Icon name="wifioff" /><span class="grow"><b>La console de {session.teacher} n'est plus connectée</b> : la séance continue sur les postes. Cette console s'y retrouvera à son retour.</span>
      </div>
    {/if}
    {#if session.cast}
      {@const c = session.cast}
      <div class="banner cast">
        <Icon name="cast" /><span class="grow">
          <b>{c.source === null ? (lead ? 'Vous diffusez votre écran' : `${session.teacher} diffuse son écran`) : `L'écran du ${c.source_name} est montré`}</b>
          {c.source === null && c.zone ? ' (une zone)' : ''} à {c.all ? 'toute la séance' : `${c.targets} poste${c.targets > 1 ? 's' : ''}`}
          · reçue par <span class="mono">{c.receiving}/{c.targets}</span>
          {#if c.share.t === 'asking'} · en attente de l'accord de l'élève{/if}
        </span>
        {#if lead}<button type="button" class="btn" onclick={() => call('stop_cast')}><Icon name="x" />Arrêter la diffusion</button>{/if}
      </div>
    {/if}
    {#if session.exam}
      <div class="banner exam">
        <Icon name="exam" /><span class="grow"><b>Mode examen</b> jusqu'à <span class="mono">{hhmm(session.exam.end_ms)}</span> · web : {sitesText(session.exam.sites)}{session.apps_all.length ? ' · applications interdites fermées' : ''}</span>
        {#if lead}
          <button type="button" class="btn" data-pop-toggle onclick={() => (ui.pop = 'exam')}>Modifier…</button>
          <button type="button" class="btn" onclick={() => call('set_exam', { endMs: null, sites: [] })}>Quitter le mode examen</button>
        {/if}
      </div>
    {/if}
    {#if session.pause_all !== null}
      <div class="banner">
        <Icon name="pause" /><span class="grow"><b>Écrans en pause</b> · « {session.pause_all} »</span>
        {#if lead}<button type="button" class="btn" onclick={() => call('set_pause', { members: [], message: null })}><Icon name="play" />Reprendre</button>{/if}
      </div>
    {/if}
    {#if session.web_all !== null}
      <div class="banner">
        <Icon name="globe" /><span class="grow"><b>Filtrage web</b> · {webText(session.web_all)}{session.exam ? ', de nouveau après l’examen' : ''} · cesse au plus tard à <span class="mono">{hhmm(session.end_ms)}</span></span>
        {#if lead}<button type="button" class="btn" onclick={() => call('set_web', { members: [], policy: null })}>Lever le filtrage</button>{/if}
      </div>
    {/if}
    {#if session.apps_all.length}
      <div class="banner">
        <Icon name="appx" /><span class="grow"><b>Applications interdites</b> · {session.apps_all.join(', ')}</span>
        {#if lead}<button type="button" class="btn" onclick={() => call('set_banned_apps', { members: [], apps: [] })}>Lever l'interdiction</button>{/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  .banners { display: flex; flex-direction: column; gap: 6px; }
  .banner {
    display: flex; flex-wrap: wrap; align-items: center; gap: 6px 12px; padding: 7px 12px; border-radius: 10px; font-size: 14px;
    border: 1px solid var(--line); background: var(--surface);
  }
  .banner :global(.ic) { color: var(--restrict); }
  .banner.exam { background: var(--restrict-soft); border-color: color-mix(in srgb, var(--restrict) 40%, transparent); }
  .banner.cast { background: var(--accent-soft); border-color: color-mix(in srgb, var(--accent) 40%, transparent); }
  .banner.cast :global(.ic) { color: var(--accent); }
  .banner .btn :global(.ic) { color: inherit; }
  .grow { flex: 1; }
</style>
