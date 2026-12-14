<template>
  <canvas ref="canvasRef" class="flow-background" aria-hidden="true"></canvas>
</template>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';

const canvasRef = ref<HTMLCanvasElement | null>(null);

onMounted(() => {
  const canvas = canvasRef.value;
  const ctx = canvas?.getContext('2d');
  if (!canvas || !ctx) return;

  const motion = window.matchMedia('(prefers-reduced-motion: reduce)');
  const particles = Array.from({ length: 90 }, () => ({
    x: Math.random(),
    y: Math.random(),
    vx: (Math.random() - 0.5) * 18,
    vy: (Math.random() - 0.5) * 18 - 6,
    size: Math.random() * 1.5 + 0.5,
    alpha: Math.random() * 0.3 + 0.06,
  }));

  let frame = 0;
  let last = 0;
  let time = 0;

  const draw = (elapsed: number) => {
    const { width, height } = canvas;
    const dark = document.documentElement.dataset.theme !== 'light';
    const colors = dark
      ? ['#8ca2e4', '#c0b086', '#a0afd7', '#d66e58']
      : ['#121d3e', '#847652', '#121d3e', '#b03b28'];
    const opacity = dark ? [0.2, 0.1, 0.06, 0.06] : [0.14, 0.12, 0.05, 0.06];

    ctx.clearRect(0, 0, width, height);
    time += elapsed * 0.12;
    for (let i = 0; i < colors.length; i++) {
      ctx.beginPath();
      ctx.lineWidth = i === 0 ? 1.6 : 1;
      ctx.strokeStyle = colors[i];
      ctx.globalAlpha = opacity[i];
      for (let x = 0; x <= width + 10; x += 10) {
        const y = 0.5
          + Math.sin(x * 0.003 + time + i * 1.5) * 0.2
          + Math.sin(x * 0.006 - time * 1.2 + i * 0.8) * 0.15
          + Math.sin(x * 0.01 + time * 0.8 + Math.PI * i) * 0.05;
        ctx.lineTo(x, y * height);
      }
      ctx.stroke();
    }

    // Normalized positions keep particles spread across window resizes
    ctx.fillStyle = dark ? '#c8d2f0' : '#121d3e';
    for (const p of particles) {
      p.x = (p.x + p.vx * elapsed / width + 1) % 1;
      p.y = (p.y + p.vy * elapsed / height + 1) % 1;
      ctx.globalAlpha = p.alpha;
      ctx.beginPath();
      ctx.arc(p.x * width, p.y * height, p.size, 0, Math.PI * 2);
      ctx.fill();
    }
  };

  const tick = (now: number) => {
    const delta = now - last;
    if (delta >= 32) {
      draw(Math.min(delta, 100) / 1000);
      last = now;
    }
    frame = requestAnimationFrame(tick);
  };

  const refresh = () => {
    cancelAnimationFrame(frame);
    if (document.hidden || !window.innerWidth || !window.innerHeight) return;
    canvas.width = window.innerWidth;
    canvas.height = window.innerHeight;
    draw(0);
    if (!motion.matches) {
      last = performance.now();
      frame = requestAnimationFrame(tick);
    }
  };

  const theme = new MutationObserver(refresh);
  theme.observe(document.documentElement, { attributeFilter: ['data-theme'] });
  window.addEventListener('resize', refresh);
  document.addEventListener('visibilitychange', refresh);
  motion.addEventListener('change', refresh);
  refresh();

  onBeforeUnmount(() => {
    theme.disconnect();
    window.removeEventListener('resize', refresh);
    document.removeEventListener('visibilitychange', refresh);
    motion.removeEventListener('change', refresh);
    cancelAnimationFrame(frame);
  });
});
</script>

<style scoped>
.flow-background {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
}
</style>
