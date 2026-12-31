// Shows the invite in the address of this page. What the link says goes into the page as text only.
'use strict';

const element = (id) => document.getElementById(id);

function show() {
  // In somebody else's frame, a press could be had by trickery.
  if (window.top !== window.self) return;
  const invite = readInvite(location.hash);
  element('broken').hidden = invite !== null;
  element('invite').hidden = invite === null;
  element('copied').textContent = '';
  if (!invite) return;
  element('org').textContent = invite.org;
  element('servers').textContent = invite.addresses.join(', ') || 'not named';
  element('open').href = `oniontato://join/${invite.code}`;
}

element('copy').addEventListener('click', () => {
  navigator.clipboard.writeText(location.href).then(
    () => (element('copied').textContent = 'Copied.'),
    () => (element('copied').textContent = 'Copying is not allowed here: copy the address bar.'),
  );
});
window.addEventListener('hashchange', show);
show();
