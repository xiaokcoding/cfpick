import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

const root = fileURLToPath(new URL('.', import.meta.url));
const assets = fileURLToPath(new URL('../assets/', import.meta.url));
const iconPath = fileURLToPath(new URL('../assets/cfpick.svg', import.meta.url));

function inlineFavicon(): Plugin {
  return {
    name: 'cfpick-inline-favicon',
    transformIndexHtml() {
      const svg = readFileSync(iconPath, 'utf8').replace(/\s+/g, ' ').trim();
      return [
        {
          tag: 'link',
          attrs: { rel: 'icon', href: `data:image/svg+xml,${encodeURIComponent(svg)}` },
          injectTo: 'head',
        },
      ];
    },
  };
}

export default defineConfig({
  plugins: [svelte(), inlineFavicon()],
  base: '/',
  server: {
    proxy: {
      '/api': 'http://127.0.0.1:8787',
      '/map.json': 'http://127.0.0.1:8787',
    },
  },
  build: {
    outDir: assets,
    emptyOutDir: false,
    cssCodeSplit: false,
    assetsInlineLimit: 0,
    rollupOptions: {
      input: `${root}index.html`,
      output: {
        entryFileNames: 'app.js',
        chunkFileNames: 'chunk-[name].js',
        assetFileNames: (info) => {
          const name = info.names?.[0] ?? info.name ?? '';
          return name.endsWith('.css') ? 'style.css' : 'assets/[name][extname]';
        },
      },
    },
  },
});
