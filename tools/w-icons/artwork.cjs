// The two optical sizes share the same silhouettes. The small cuts are for 16–24 px.
// All lettering is outlined so the exported SVGs have no font dependencies.
function linear(id, coords, colors) {
  const [x1, y1, x2, y2] = coords;
  const stops = colors.map((color, i) =>
    `      <stop offset="${i / (colors.length - 1)}" stop-color="${color}"/>`).join('\n');
  return `<linearGradient id="${id}" gradientUnits="userSpaceOnUse" x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}">
${stops}
    </linearGradient>`;
}

function sprout(dark, small) {
  const stem = dark ? ['#93FFCC', '#38DFB4', '#22BF99'] : ['#079977', '#007B5D', '#005542'];
  const leaf = dark ? ['#EBFF97', '#9AF474', '#3EE49F'] : ['#A8DE31', '#4DC641', '#00A673'];
  const letter = small
    ? 'M4 58H48L80 157L108 77Q112 65 124 65H140L172 157L195 90L224 96L187 206Q184 216 170 216H153L124 135L96 206Q93 216 80 216H61Z'
    : 'M5 57H31C45 57 50 62 54 75L80 159L106 80C109 70 116 65 126 65H140L170 159Q193 90 229 61Q214 88 206 129L186 197C183 207 177 213 164 213H153L123 127L99 197C96 207 89 213 77 213H62Z';
  return `<defs>
    ${linear('stem', [70, 57, 118, 214], stem)}
    ${linear('blade', [246, 30, 188, 120], leaf)}
  </defs>
  <path fill="url(#stem)" d="${letter}"/>
  <path fill="url(#blade)" d="${small
    ? 'M185 116C176 62 208 38 251 29C253 81 237 109 185 116Z'
    : 'M182 109C168 58 204 38 250 25C253 80 239 110 199 115C205 96 220 77 229 61C209 76 194 94 182 109Z'}"/>`;
}

function journal(dark, small) {
  const cover = dark ? ['#B2E9FF', '#73C4FF', '#6593FF'] : ['#3889FF', '#2567ED', '#143CBF'];
  const spine = dark ? ['#4A7DF1', '#C3EAFF', '#67B1FF'] : ['#0E329F', '#4081FB', '#1242BD'];
  const back = dark ? '#416AC8' : '#0E2F92';
  const ink = dark ? '#09235C' : '#FFFFFF';
  const ribbon = dark ? '#FF7951' : '#FFB528';
  const w = small ? 'M40 48H74L96 125L117 58H144L165 125L186 48H218L183 172H149L130 112L112 172H78Z'
    : 'M61 54H83Q90 54 92 62L108 127L126 65Q128 60 134 60H149L168 127L183 62Q185 54 193 54H214L185 160Q183 167 176 167H155L137 108L121 161Q119 167 112 167H91Z';
  return `<defs>
    ${linear('cover', [86, 10, 171, 202], cover)}
    ${linear('spine', [21, 96, 53, 96], spine)}
    ${linear('pages', [100, 197, 100, 226], ['#A3BBE4', '#F5FAFF', '#E4EEFF'])}
    ${linear('tab', [173, 196, 173, 239], dark ? ['#C54529', '#FF7855', '#FF9566'] : ['#DA680C', '#FFB528', '#FFCA31'])}
  </defs>
  <path fill="${back}" d="M21 65H234V226Q234 238 222 238H48C31 238 21 227 21 210Z"/>
  <path fill="url(#pages)" d="M49 193H226Q221 211 226 226H49C29 226 29 193 49 193Z"/>
  ${small ? '' : '<path fill="#B4CEEF" d="M45 209Q120 205 224 206V210H45ZM43 218Q113 214 224 215V217Z"/>'}
  <path fill="${small ? ribbon : 'url(#tab)'}" d="M${small ? '150 191H198V251L174 237L150 251' : '153 190H195V251L174 237L153 251'}Z"/>
  <path fill="url(#cover)" d="M21 39Q21 9 52 9H214Q235 9 235 31V180Q235 198 218 198H49Q21 198 21 218Z"/>
  ${small ? '' : `<path fill="url(#spine)" d="M21 39Q21 9 52 9H53V198H49Q21 198 21 218Z"/>
  <path stroke="${back}" opacity=".35" stroke-width="2" d="M53 10V197"/>
  <path fill="white" opacity=".25" d="M52 9H214Q232 9 235 27Q228 13 213 13H52Q26 13 21 39Q21 9 52 9Z"/>`}
  <path fill="${ink}" d="${w}"/>`;
}

// A continuous scalloped edge. Tangents on either side of each join meet.
function sealEdge() {
  const angle = Math.PI / 7;
  const point = (r, a) => [128 + r * Math.sin(a), 128 - r * Math.cos(a)]
    .map(x => x.toFixed(2)).join(' ');
  let edge = 'M' + point(121, 0);
  for (let i = 0; i < 14; i++) {
    const p = i * angle;
    edge += 'C' + point(122.8, p + angle * .29) + ' ' + point(110.8, p + angle * .29) + ' ' + point(110.8, p + angle * .5);
    edge += 'S' + point(122.8, p + angle * .71) + ' ' + point(121, p + angle);
  }
  return edge + 'Z';
}

function press(dark, small) {
  const paper = dark ? '#FFDDD0' : '#E23D21';
  const ink = dark ? '#A32C18' : '#FFF6DF';
  const w = small
    ? 'M33 72H101V85H85L110 147L128 102L122 85H109V72H168V85H152L176 147L198 85H181V72H226V85H216L176 191H156L137 133L113 191H94L48 85H33Z'
    : 'M36 74H98V83C85 83 83 85 87 96L108 151L126 104L122 94C118 85 116 83 106 83V74H169V83C154 83 151 85 155 96L175 151L193 98C197 86 193 83 181 83V74H222V83C214 84 211 87 206 99L173 188H161L133 121L107 188H95L55 95C51 86 49 83 36 83Z';
  return `<path fill="${paper}" d="${sealEdge()}"/>
  <path fill="${ink}" transform="translate(10.24 0) scale(.92 1)" d="${w}"/>`;
}

function flow(dark, small) {
  const left = dark ? ['#EDBBFF', '#BE86FF', '#9368FF'] : ['#BF6DFF', '#883DFF', '#5531DE'];
  const right = dark ? ['#B598FF', '#748DFF', '#42F2FA'] : ['#9858FA', '#4653ED', '#00BEDF'];
  const glint = dark ? '#E5FCFF' : '#ADFAFF';
  const first = 'M32 60L47 155C54 203 105 204 115 157L128 99';
  const last = 'M128 99L141 157C151 204 202 203 209 155L216 115';
  return `<defs>
    ${linear('left', [43, 53, 78, 195], left)}
    ${linear('right', [128, 100, 214, 150], right)}
    ${linear('shade', [88, 145, 132, 154], ['#6123ED00', '#3600AE52', '#210080B0'])}
    <radialGradient id="dot" cx="32%" cy="18%" r="82%">
      <stop stop-color="${glint}"/><stop offset=".42" stop-color="${right[2]}"/>
      <stop offset="1" stop-color="${dark ? '#48CCFF' : '#0088ED'}"/>
    </radialGradient>
  </defs>
  <g fill="none" stroke-width="${small ? 46 : 44}" stroke-linecap="round" stroke-linejoin="round">
    <path stroke="url(#left)" d="${first}"/>
    ${small ? '' : `<path stroke="url(#shade)" d="${first}"/>`}
    <path stroke="url(#right)" d="${last}"/>
  </g>
  ${small ? '' : `<path fill="white" fill-opacity=".48" d="M18 70Q12 44 32 44Q41 44 45 53C31 44 20 53 18 70ZM114 109C111 85 128 77 140 92Q122 83 114 109Z"/>
  <path fill="white" fill-opacity=".27" d="M153 154C166 191 191 178 199 148C194 188 160 195 153 154Z"/>`}
  <circle fill="url(#dot)" cx="225" cy="${small ? 47 : 54}" r="${small ? 24 : 22}"/>`;
}

function pixel(dark, small, size) {
  const plate = dark ? '#E1FA56' : '#252723';
  const ink = dark ? '#232620' : '#E0FF50';
  const balloon = small
    ? 'M2 1H14V2H15V3H16V11H15V12H14V13H7V14H6V15H4V13H2V12H1V11H0V3H1V2H2Z'
    : 'M4 2H28V3H30V5H31V22H30V24H28V25H15V26H13V28H11V29H8V25H4V24H2V22H1V5H2V3H4Z';
  const w = small
    ? 'M2 4H4V8H5V9H6V7H7V5H9V7H10V9H11V8H12V4H14V9H13V11H10V10H9V9H7V10H6V11H3V9H2Z'
    : 'M5 7H9V14H10V17H12V13H14V10H18V13H20V17H22V14H23V7H27V15H26V19H24V21H19V19H17V16H15V19H13V21H8V19H6V15H5Z';
  // At fractional grid scales round both halves towards the same side of the centre.
  const grid = small ? 16 : 32;
  const step = size % grid ? size : grid;
  const snap = value => Math.round(Number(value) * step / grid);
  const horizontal = n => n < grid / 2 ? snap(n) : step - snap(grid - n);
  const fit = d => d.replace(/M(\d+) (\d+)|H(\d+)|V(\d+)/g, (_, x, y, h, v) =>
    x ? 'M' + horizontal(x) + ' ' + snap(y) : h ? 'H' + horizontal(h) : 'V' + snap(v));
  return `<g shape-rendering="crispEdges" transform="scale(${256 / step})">
    <path fill="${plate}" d="${fit(balloon)}"/>
    <path fill="${ink}" d="${fit(w)}"/>
  </g>`;
}

const designs = [
  { id: 'A-Sprout', name: '新芽', draw: sprout },
  { id: 'B-Journal', name: '蓝笺', draw: journal },
  { id: 'C-Press', name: '字印', draw: press },
  { id: 'D-Flow', name: '流光', draw: flow },
  { id: 'E-Pixel', name: '像素', draw: pixel },
];

function svg(design, dark, small, size = 256) {
  return `<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">
  <title>QiNote W · ${design.name} · ${dark ? '深色' : '浅色'}${small ? ' · 小尺寸' : ''}</title>
  ${design.draw(dark, small, size)}
</svg>\n`;
}

module.exports = { designs, svg };
