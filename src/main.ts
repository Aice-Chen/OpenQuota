import { mount } from 'svelte';
import App from './App.svelte';
import MiniHubApp from './lib/MiniHubApp.svelte';
import './styles/tokens.css';
import './styles/base.css';
import './styles/layout.css';
import './styles/components.css';

const target = document.getElementById('app');

if (!target) {
  throw new Error('OpenQuota mount point was not found');
}

const isMiniHub = new URLSearchParams(window.location.search).get('view') === 'minihub';
if (isMiniHub) {
  document.documentElement.classList.add('minihub-root');
  mount(MiniHubApp, { target });
} else {
  mount(App, { target });
}
