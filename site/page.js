// Puts the box for this computer's system first and marks it. The page is complete without it.
'use strict';
const SYSTEMS = [['windows', /Windows/], ['macos', /Mac OS X|Macintosh/], ['linux', /Linux/]];
// A phone says Linux or Mac OS X too, and there is nothing for it here.
const agent = navigator.userAgent;
const found = /Android|iPhone|iPad|Mobile/.test(agent) ? undefined : SYSTEMS.find(([, sign]) => sign.test(agent));
if (found) {
  const box = document.querySelector(`[data-system="${found[0]}"]`);
  box.classList.add('yours');
  document.querySelector('[data-system]').before(box);
}
