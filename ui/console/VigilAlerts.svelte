<script lang="ts">
  // Alertes de vigilance (SPEC.md, SENS-15) : un compteur discret dans la
  // barre du haut, jamais sur la tuile ni dans un bandeau que la classe
  // pourrait voir. Il ouvre la liste : niveau, motif, poste, heure, et la
  // séance pour une console désignée ; jamais le texte de l'élève. « Vu »
  // oublie l'alerte.
  import Icon from '$shared/Icon.svelte';
  import { hhmm } from '$shared/time';
  import type { AlertLevel } from '$shared/bindings/AlertLevel';
  import type { AlertMotive } from '$shared/bindings/AlertMotive';
  import { ui, call } from './store.svelte';
  import { outside } from './outside';

  const alerts = $derived(ui.view!.vigil_alerts);
  const concerning = $derived(alerts.some((a) => a.level === 'concerning'));
  let open = $state(false);
  // La liste s'ouvre du côté où elle a la place : la barre du haut passe
  // sur deux lignes pendant une séance, et le bouton peut être à gauche.
  let anchor: HTMLDivElement | undefined = $state();
  let toRight = $state(false);

  function toggle() {
    if (!open && anchor) toRight = anchor.getBoundingClientRect().left + 470 < window.innerWidth;
    open = !open;
  }

  const LEVEL: Record<AlertLevel, string> = { watch: 'À surveiller', concerning: 'Préoccupant' };
  const MOTIVE: Record<AlertMotive, string> = {
    insult: 'Propos insultants ou violents',
    harassment: 'Harcèlement possible',
    distress: 'Détresse possible',
  };

  $effect(() => {
    if (alerts.length === 0) open = false;
  });
</script>

{#if alerts.length}
  <div class="vigil" bind:this={anchor}>
    <button type="button" class="btn" class:hot={concerning} data-pop-toggle aria-expanded={open} onclick={toggle} title="Alertes de vigilance">
      <Icon name="shield" />Vigilance <span class="n mono">{alerts.length}</span>
    </button>
    {#if open}
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <div class="list" class:right={toRight} role="dialog" aria-label="Alertes de vigilance" tabindex="-1" use:outside={() => (open = false)} onkeydown={(e) => e.key === 'Escape' && (open = false)}>
        <h3>Alertes de vigilance</h3>
        {#each alerts as a (a.id)}
          <div class="row" class:hot={a.level === 'concerning'}>
            <span class="grow">
              <b>{LEVEL[a.level]}</b> · {MOTIVE[a.motive]} · {a.station}{a.room ? `, ${a.room}` : ''} · <span class="mono">{hhmm(a.at_ms)}</span>
              {#if a.teacher}<small>séance de {a.teacher}</small>{/if}
            </span>
            <button type="button" class="btn ghost" onclick={() => call('dismiss_vigil_alert', { id: a.id })}>Vu</button>
          </div>
        {/each}
        <p class="note">Une alerte est une indication à vérifier avec tact, pas une preuve. Rien de ce que l'élève a écrit n'est transmis.</p>
      </div>
    {/if}
  </div>
{/if}

<style>
  .vigil { position: relative; }
  .btn.hot { color: var(--late); border-color: color-mix(in srgb, var(--late) 45%, var(--line)); }
  .n { font-weight: 700; }
  .list {
    position: absolute; top: calc(100% + 8px); right: 0; width: min(460px, calc(100vw - 32px)); background: var(--surface); color: var(--ink);
    border: 1px solid var(--line); border-radius: 12px; box-shadow: 0 12px 40px rgba(0, 0, 0, 0.22); padding: 12px; z-index: 40;
    display: flex; flex-direction: column; gap: 8px; max-height: min(72vh, 560px); overflow: auto;
  }
  .list.right { right: auto; left: 0; }
  h3 { margin: 0; font-size: 15px; }
  .row { display: flex; align-items: center; gap: 10px; padding: 7px 9px; border: 1px solid var(--line); border-radius: 9px; font-size: 14px; }
  .row.hot { border-color: color-mix(in srgb, var(--late) 45%, var(--line)); background: var(--late-soft); }
  .row small { display: block; color: var(--muted); font-size: 12.5px; }
  .grow { flex: 1; min-width: 0; }
  .note { margin: 0; font-size: 13px; color: var(--muted); }
</style>
