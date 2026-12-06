import { mount } from 'svelte';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import './app.css';
import Flyout from './Flyout.svelte';
import Main from './Main.svelte';

const isFlyout = getCurrentWebviewWindow().label === 'flyout';
if (isFlyout) document.body.classList.add('flyout');
export default mount(isFlyout ? Flyout : Main, { target: document.getElementById('app')! });
