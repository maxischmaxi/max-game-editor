# Writes the wordmark at the top of the README: python3 tools/logo.py docs/assets/logo.svg [Orbitron Black.ttf]
# needs fonttools; the glyphs become outlines, the svg needs no font.
import sys, subprocess
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.boundsPen import BoundsPen
font=TTFont(sys.argv[2] if len(sys.argv) > 2 else "/usr/share/fonts/Orbitron Black.ttf"); gs=font.getGlyphSet(); cmap=font.getBestCmap()
def word(text, track):
    x=0; parts=[]
    for ch in text:
        g=gs[cmap[ord(ch)]]; pen=SVGPathPen(gs)
        g.draw(TransformPen(pen,(1,0,0,-1,x,0))); parts.append(pen.getCommands())
        x+=g.width+track
    return " ".join(parts), x-track
W,H=1280,360
max_d,max_w=word("MAX",40); ge_d,ge_w=word("GAMEEDITOR",40)
# one line: MAX in magenta, GAMEEDITOR in cyan; scale to fit
tag_d,tag_w=word("GAME ENGINE  +  EDITOR  +  BEVY",300); ts=22/720
gap=110; total=max_w+gap+ge_w; s=(W-200)/total; cap=720*s
x0=(W-total*s)/2; base=H/2+cap/2-28
def g(d,x,fill,glow):
    return f'''<g transform="translate({x:.1f} {base:.1f}) scale({s:.4f})">
    <path d="{d}" fill="none" stroke="{glow}" stroke-width="60" opacity=".55" filter="url(#bloom)"/>
    <path d="{d}" fill="url(#{fill})" stroke="{glow}" stroke-width="10"/>
    <path d="{d}" fill="none" stroke="#fff" stroke-width="7" opacity=".85"/>
  </g>'''
grid=[]
hz=base+92
for i in range(-14,15):
    grid.append(f'<line x1="{W/2+i*20:.0f}" y1="{hz:.0f}" x2="{W/2+i*170:.0f}" y2="{H}"/>')
y=hz; step=5
while y<H:
    grid.append(f'<line x1="0" y1="{y:.1f}" x2="{W}" y2="{y:.1f}"/>'); step*=1.45; y+=step
svg=f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" aria-label="MaxGameEditor">
  <title>MaxGameEditor</title>
  <defs>
    <linearGradient id="sky" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#07021a"/><stop offset=".62" stop-color="#1a0638"/><stop offset="1" stop-color="#05010f"/>
    </linearGradient>
    <radialGradient id="sun" cx=".5" cy="{hz/H:.3f}" r=".55">
      <stop offset="0" stop-color="#ff2bd6" stop-opacity=".45"/><stop offset=".5" stop-color="#7a1cff" stop-opacity=".18"/><stop offset="1" stop-color="#000" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="pink" x1="0" y1="-720" x2="0" y2="0" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#ffd1f5"/><stop offset=".45" stop-color="#ff3ad8"/><stop offset="1" stop-color="#b3007e"/>
    </linearGradient>
    <linearGradient id="cyan" x1="0" y1="-720" x2="0" y2="0" gradientUnits="userSpaceOnUse">
      <stop offset="0" stop-color="#e6fdff"/><stop offset=".45" stop-color="#21e6ff"/><stop offset="1" stop-color="#0060ff"/>
    </linearGradient>
    <linearGradient id="fade" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#fff" stop-opacity="0"/><stop offset="1" stop-color="#fff" stop-opacity="1"/>
    </linearGradient>
    <mask id="floor"><rect x="0" y="{hz:.0f}" width="{W}" height="{H-hz:.0f}" fill="url(#fade)"/></mask>
    <filter id="bloom" x="-20%" y="-60%" width="140%" height="220%"><feGaussianBlur stdDeviation="9"/></filter>
    <filter id="soft"><feGaussianBlur stdDeviation="1.2"/></filter>
    <clipPath id="card"><rect width="{W}" height="{H}" rx="28"/></clipPath>
  </defs>
  <g clip-path="url(#card)">
    <rect width="{W}" height="{H}" fill="url(#sky)"/>
    <rect width="{W}" height="{H}" fill="url(#sun)"/>
    <g stroke="#ff3ad8" stroke-width="1.4" opacity=".7" mask="url(#floor)">{"".join(grid)}</g>
    <line x1="0" y1="{hz:.0f}" x2="{W}" y2="{hz:.0f}" stroke="#ff9cf0" stroke-width="2" filter="url(#soft)"/>
    <g transform="translate({(W-tag_w*ts)/2:.1f} {base+62:.0f}) scale({ts:.4f})"><path d="{tag_d}" fill="#bff6ff" opacity=".9"/></g>
    {g(max_d,x0,"pink","#ff2bd6")}
    {g(ge_d,x0+(max_w+gap)*s,"cyan","#00d9ff")}
  </g>
</svg>
'''
open(sys.argv[1],'w').write(svg)
