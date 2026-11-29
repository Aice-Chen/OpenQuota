import { mount } from 'svelte';
import App from './App.svelte';
import DesktopDashboardApp from './lib/dashboard/DesktopDashboardApp.svelte';
import MiniHubApp from './lib/MiniHubApp.svelte';
import './styles/tokens.css';
import './styles/base.css';
import './styles/layout.css';
import './styles/components.css';

const target = document.getElementById('app');

if (!target) {
  throw new Error('OpenQuota mount point was not found');
}

const view = new URLSearchParams(window.location.search).get('view');
if (view === 'minihub') {
  document.documentElement.classList.add('minihub-root');
  mount(MiniHubApp, { target });
} else if (view === 'dashboard') {
  document.documentElement.classList.add('dashboard-window-root');
  mount(DesktopDashboardApp, { target });
} else {
  mount(App, { target });
}
