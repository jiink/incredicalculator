// The simulator on the home page.
import { mountSimulator } from './sim.js';

// What the home page's calculator starts with typed in, as the
// `KeyboardEvent.code`s of its keys (see KEY_LAYOUT in sim.js). An array
// entry holds keys together, such as ['ShiftLeft', 'Digit1'].
// Shift+9 types `0x`, and pressing it again turns that into `0b`.
const SHIFT = (code) => ['ShiftLeft', code];
const HEX = SHIFT('Digit9');
const A = SHIFT('Digit0');
const SHIFT_LEFT = SHIFT('Minus'); // <<
const OPEN = SHIFT('Digit7');
const CLOSE = SHIFT('Digit8');
const XOR = SHIFT('Equal'); // ^

const STARTING_KEYS = [
  // 0xA5<<2 =
  HEX, A, 'Digit5', SHIFT_LEFT, 'Digit2', 'Equal',
  // (0xA5<<2)^0b1100
  OPEN, HEX, A, 'Digit5', SHIFT_LEFT, 'Digit2', CLOSE, XOR,
  HEX, HEX, 'Digit1', 'Digit1', 'Digit0', 'Digit0',
];

// Keys only reach the calculator while it has focus, so the page can still
// scroll. Default settings, so the keys above go to the programmer calculator
// whatever startup app the visitor picked in the simulator.
const sim = await mountSimulator(document.getElementById('simulator'), {
  keyboard: 'focus',
  settings: 'default',
});
sim.pressKeys(STARTING_KEYS);
