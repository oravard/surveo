import { mount } from 'svelte';
import '$shared/base.css';
// L'agent est toujours sombre, quel que soit le thème du système.
import '$shared/dark.css';
import App from './App.svelte';

mount(App, { target: document.getElementById('app')! });
