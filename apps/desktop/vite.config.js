import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react()],
  build: {
    target: 'chrome120',
    // Sin recursos incrustados: la política de contenido solo admite archivos propios.
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
    rollupOptions: { input: ['index.html', 'consent.html', 'indicator.html', 'viewer.html'] },
  },
});
