import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('.', import.meta.url));
const assets = fileURLToPath(new URL('../assets/', import.meta.url));

export default defineConfig({
  plugins: [svelte()],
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
