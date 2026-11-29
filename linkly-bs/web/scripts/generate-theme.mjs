import { readFile, writeFile } from 'node:fs/promises'

const source = new URL('../design/theme.json', import.meta.url)
const output = new URL('../assets/css/theme.generated.css', import.meta.url)
const theme = JSON.parse(await readFile(source, 'utf8'))
const shades = theme.style.tokenShades
const declarations = mode => Object.entries(shades)
  .filter(([, value]) => value[mode] !== undefined)
  .map(([token, value]) => `    ${token}: var(--ui-color-neutral-${value[mode]});`)
  .join('\n')
const css = `@theme {
  --font-sans: "${theme.font.sans} Variable", sans-serif;
}

@layer theme {
  :root {
    --ui-radius: ${theme.radius}rem;
  }
  :root:not(.dark), .light {
${declarations('light')}
  }
  .dark {
${declarations('dark')}
  }
}

@layer base {
  html {
    letter-spacing: ${theme.font.letterSpacing}em;
  }
}
`
if (process.argv.includes('--check')) {
  const current = await readFile(output, 'utf8').catch(() => '')
  if (current !== css) {
    console.error('Generated theme CSS differs from design/theme.json. Run node scripts/generate-theme.mjs.')
    process.exitCode = 1
  }
} else {
  await writeFile(output, css)
}
