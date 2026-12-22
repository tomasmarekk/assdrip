import { defineConfig } from "vite";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [tailwindcss()],
  build: {
    target: "es2022",
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            { name: "graphics", test: /[\\/]node_modules[\\/]three[\\/]/ },
            { name: "controls", test: /[\\/]node_modules[\\/]@heroui[\\/]/ },
          ],
        },
      },
    },
  },
});
