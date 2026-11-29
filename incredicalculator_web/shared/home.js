// The simulator on the home page.
import { mountSimulator } from './sim.js';

// Keys only reach the calculator while it has focus, so the page can still scroll.
await mountSimulator(document.getElementById('simulator'), { keyboard: 'focus' });
