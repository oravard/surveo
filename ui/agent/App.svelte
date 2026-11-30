<script lang="ts">
  // Fenêtres de l'agent, choisies par l'ancre de l'adresse (main.rs) :
  // #indicator (REJ-4, MAIT-1), #identify/<numéro> (SALLE-4), #pause
  // (ECRAN-1), #notice (AGENT-4), #panel (AGENT-3), #poll (SONDAGE-2),
  // #message (MSG-2), #cast (DIFF-2), #consent (DIFF-4), #vigil (SENS-16),
  // #error.
  import Indicator from './Indicator.svelte';
  import Identify from './Identify.svelte';
  import Pause from './Pause.svelte';
  import Notice from './Notice.svelte';
  import StartupError from './StartupError.svelte';
  import StudentPanel from './StudentPanel.svelte';
  import PollCard from './PollCard.svelte';
  import MessageCard from './MessageCard.svelte';
  import CastView from './CastView.svelte';
  import Consent from './Consent.svelte';
  import VigilNotice from './VigilNotice.svelte';

  const route = location.hash.slice(1);
  // Le CSS de toutes les fenêtres est livré d'un bloc : chaque fenêtre ne
  // style son `body` que sous son nom (`body[data-window=…]`).
  document.body.dataset.window = route.split('/')[0] || 'error';
</script>

{#if route === 'indicator'}
  <Indicator />
{:else if route.startsWith('identify/')}
  <Identify number={decodeURIComponent(route.slice('identify/'.length))} />
{:else if route === 'pause'}
  <Pause />
{:else if route === 'notice'}
  <Notice />
{:else if route === 'panel'}
  <StudentPanel />
{:else if route === 'poll'}
  <PollCard />
{:else if route === 'message'}
  <MessageCard />
{:else if route === 'cast'}
  <CastView />
{:else if route === 'consent'}
  <Consent />
{:else if route === 'vigil'}
  <VigilNotice />
{:else}
  <StartupError />
{/if}
