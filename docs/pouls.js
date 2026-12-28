// Le PC d'exemple : la courbe suit les programmes encore ouverts, en arrêter un la fait descendre.
const une = document.querySelector('[data-pouls]');
const toile = une.querySelector('[data-courbe]');
const dit = une.querySelector('[data-dit]');
const total = une.querySelector('[data-total]');
const lignes = [...une.querySelectorAll('[data-charge]')];
const calme = matchMedia('(prefers-reduced-motion: reduce)').matches;
const N = 140;
const FOND = 2;

let cible = 0;
let valeur = 0;
let points = [];
const somme = () => FOND + lignes.filter(l => !l.classList.contains('parti')).reduce((s, l) => s + +l.dataset.charge, 0);
// Une petite agitation régulière, pour que la courbe vive sans hasard.
const agite = i => Math.sin(i * 0.9) * 2.2 + Math.sin(i * 0.37 + 1) * 2.6 + Math.sin(i * 2.3) * 1.1;

function remplit() {
  cible = valeur = somme();
  points = Array.from({ length: N }, (_, i) => Math.max(1, Math.min(98, valeur * Math.min(1, 0.22 + i / (N * 0.55)) + agite(i))));
}

function dessine(glisse) {
  const r = devicePixelRatio || 1;
  const { clientWidth: w, clientHeight: h } = toile;
  if (toile.width !== Math.round(w * r) || toile.height !== Math.round(h * r)) {
    toile.width = Math.round(w * r);
    toile.height = Math.round(h * r);
  }
  const c = toile.getContext('2d');
  c.setTransform(r, 0, 0, r, 0, 0);
  c.clearRect(0, 0, w, h);
  // La courbe s'arrête avant le bord, pour laisser la place du chiffre ; son ombre descend sous la capture.
  const bout = Math.min(w * 0.86, w - 118);
  const sol = h - parseFloat(getComputedStyle(toile.parentElement).getPropertyValue('--sous'));
  const pas = bout / (N - 2);
  const y = v => sol - 8 - (sol - 26) * v / 100;
  const chaud = c.createLinearGradient(0, 0, 0, sol);
  chaud.addColorStop(0, '#ff5a3c');
  chaud.addColorStop(0.55, '#ffb020');
  chaud.addColorStop(1, '#ffd27a');
  c.beginPath();
  points.forEach((v, i) => c.lineTo((i - glisse) * pas, y(v)));
  const fin = (points.length - 1 - glisse) * pas;
  const haut = y(points[points.length - 1]);
  c.strokeStyle = chaud;
  c.lineWidth = 4;
  c.lineJoin = c.lineCap = 'round';
  c.stroke();
  c.lineTo(fin, h);
  c.lineTo(-pas, h);
  c.globalAlpha = 0.16;
  c.fillStyle = chaud;
  c.fill();
  c.globalAlpha = 1;
  c.beginPath();
  c.arc(fin, haut, 7, 0, 7);
  c.fillStyle = '#fff';
  c.fill();
  total.parentElement.style.transform = `translate(${Math.min(fin + 16, w - 100)}px, ${Math.max(0, haut - 24)}px)`;
}

function verdict() {
  const reste = lignes.filter(l => !l.classList.contains('parti'));
  const gros = reste[0];
  if (!gros) return 'Plus rien ne tourne. Clique sur la courbe pour recommencer.';
  if (+gros.dataset.charge > 30) return `${gros.querySelector('b').textContent} fait ramer ce PC d'exemple.`;
  return 'Rien ne ralentit ce PC d\'exemple.';
}

une.querySelector('ul').addEventListener('click', e => {
  const b = e.target.closest('button');
  if (!b) return;
  const l = b.closest('li');
  if ('vital' in l.dataset) {
    dit.textContent = 'Client de Windows est vital : l\'arrêter éteindrait le PC. Refusé.';
    if (!calme) l.animate([{ transform: 'none' }, { transform: 'translateX(-6px)' }, { transform: 'translateX(6px)' }, { transform: 'none' }], 240);
    return;
  }
  l.classList.add('parti');
  b.disabled = true;
  dit.textContent = verdict();
  cible = somme();
  if (calme) {
    remplit();
    total.textContent = `${Math.round(valeur)} %`;
    dessine(1);
  }
});
toile.addEventListener('click', () => {
  lignes.forEach(l => { l.classList.remove('parti'); l.querySelector('button').disabled = false; });
  dit.textContent = verdict();
  cible = somme();
  if (calme) { remplit(); total.textContent = `${Math.round(valeur)} %`; dessine(1); }
});

remplit();
total.textContent = `${Math.round(valeur)} %`;
dessine(1);
addEventListener('resize', () => dessine(1));
if (!calme) {
  let t0 = performance.now();
  let i = N;
  let visible = true;
  new IntersectionObserver(e => { visible = e[0].isIntersecting; if (visible) { t0 = performance.now(); requestAnimationFrame(image); } }).observe(toile);
  const PAS = 90;
  function image(t) {
    if (!visible) return;
    while (t - t0 >= PAS) {
      t0 += PAS;
      valeur += (cible - valeur) * 0.22;
      points.push(Math.max(1, Math.min(98, valeur + agite(i++))));
      if (points.length > N) points.shift();
      if (i % 6 === 0 || Math.abs(cible - valeur) > 2) total.textContent = `${Math.round(valeur)} %`;
    }
    dessine((t - t0) / PAS);
    requestAnimationFrame(image);
  }
}
