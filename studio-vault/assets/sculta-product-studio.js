/* Clipnic Sculta Product Studio Look-Dev Preset (window.ScultaStudio).
 * Apache-2.0, 100% offline file:// safe, zero external network assets.
 * Requires vendor/three.min.js (window.THREE), vendor/om.js (window.OM), and vendor/om-three.js (window.OM3).
 *
 * Upgrades Sculta v0.4.7 watertight Y-up GLB exports inside huashu-motion object-3d films with:
 *   1. True 32-bit float HDR studio softbox PMREM lighting (radiance > 1.0 up to 14 EV).
 *   2. Procedural CNC brushed-metal, bead-blasted anodized, matte keycap, and clearcoat glass PBR maps.
 *   3. Automatic Box3 SI-meter normalization onto y = 0, grounded contact shadows, and named-part pivots.
 *   4. Crisp live CanvasTexture OLED/display overlays synced to timeline progress.
 */
(function () {
  const ScultaStudio = (window.ScultaStudio = {});
  const T = () => window.THREE;

  function seededNoise(seed) {
    let s = seed >>> 0;
    return () => {
      s = (1664525 * s + 1013904223) >>> 0;
      return s / 4294967296;
    };
  }

  // Generate a true floating-point equirectangular HDR studio softbox environment.
  // Softbox radiance peaks above 1.0 (8 to 14 EV) so ACES Filmic tone mapping produces
  // genuine specular streaks on brushed aluminum, brass, copper, and glass bevels.
  // Automatically checks OES_texture_float_linear and falls back to HalfFloatType (or
  // NearestFilter) on WebGL2 drivers lacking float linear filtering.
  function buildFloatHdrStudioTexture(renderer, opts = {}) {
    const THREE = T();
    const w = opts.width || 1024;
    const h = opts.height || 512;
    const data = new Float32Array(w * h * 4);

    const skyTop = opts.skyTop || [0.55, 0.56, 0.59];
    const skyMid = opts.skyMid || [0.34, 0.34, 0.36];
    const floorCol = opts.floorCol || [0.07, 0.07, 0.08];

    // Studio softboxes in normalized (u, v) equirectangular coordinates (v=0 is zenith, v=1 is nadir).
    const lights = opts.softboxes || [
      // Large overhead warm-white key diffuser
      { u: 0.28, v: 0.19, ru: 0.14, rv: 0.085, color: [11.5, 11.1, 10.4], power: 2.2 },
      // Crisp cool-white back rim strip kicker
      { u: 0.74, v: 0.25, ru: 0.16, rv: 0.045, color: [9.2, 9.8, 10.8], power: 2.6 },
      // Soft side fill bounce panel
      { u: 0.52, v: 0.36, ru: 0.12, rv: 0.11, color: [3.6, 3.55, 3.5], power: 1.8 },
      // Narrow vertical studio strip for bevel catchlights
      { u: 0.10, v: 0.33, ru: 0.025, rv: 0.14, color: [13.0, 12.6, 12.0], power: 2.8 },
      // Subtle warm copper-tinted low bounce accent
      { u: 0.88, v: 0.44, ru: 0.09, rv: 0.06, color: [2.4, 1.9, 1.5], power: 1.9 },
    ];

    for (let y = 0; y < h; y++) {
      const v = (y + 0.5) / h;
      let br, bg, bb;
      if (v < 0.49) {
        const k = v / 0.49;
        br = skyTop[0] * (1 - k) + skyMid[0] * k;
        bg = skyTop[1] * (1 - k) + skyMid[1] * k;
        bb = skyTop[2] * (1 - k) + skyMid[2] * k;
      } else if (v < 0.53) {
        const k = (v - 0.49) / 0.04;
        br = skyMid[0] * (1 - k) + floorCol[0] * k;
        bg = skyMid[1] * (1 - k) + floorCol[1] * k;
        bb = skyMid[2] * (1 - k) + floorCol[2] * k;
      } else {
        const k = (v - 0.53) / 0.47;
        const fade = 1 - 0.55 * k;
        br = floorCol[0] * fade;
        bg = floorCol[1] * fade;
        bb = floorCol[2] * fade;
      }

      for (let x = 0; x < w; x++) {
        const u = (x + 0.5) / w;
        let r = br, g = bg, b = bb;
        for (let i = 0; i < lights.length; i++) {
          const L = lights[i];
          let du = Math.abs(u - L.u);
          if (du > 0.5) du = 1.0 - du;
          const dv = v - L.v;
          const nx = du / L.ru;
          const ny = dv / L.rv;
          const dist2 = nx * nx + ny * ny;
          if (dist2 < 2.2) {
            const falloff = Math.exp(-Math.pow(dist2, L.power * 0.5) * 1.45);
            r += L.color[0] * falloff;
            g += L.color[1] * falloff;
            b += L.color[2] * falloff;
          }
        }
        const idx = (y * w + x) * 4;
        data[idx] = r;
        data[idx + 1] = g;
        data[idx + 2] = b;
        data[idx + 3] = 1.0;
      }
    }

    const gl = renderer && typeof renderer.getContext === 'function' ? renderer.getContext() : null;
    const hasFloatLinear = !gl || Boolean(gl.getExtension('OES_texture_float_linear'));
    let tex;
    if (hasFloatLinear) {
      tex = new THREE.DataTexture(data, w, h, THREE.RGBAFormat, THREE.FloatType);
      tex.magFilter = THREE.LinearFilter;
      tex.minFilter = THREE.LinearFilter;
    } else if (THREE.DataUtils && typeof THREE.DataUtils.toHalfFloat === 'function' && THREE.HalfFloatType) {
      const half = new Uint16Array(data.length);
      for (let i = 0; i < data.length; i++) {
        half[i] = THREE.DataUtils.toHalfFloat(Math.min(data[i], 65504));
      }
      tex = new THREE.DataTexture(half, w, h, THREE.RGBAFormat, THREE.HalfFloatType);
      tex.magFilter = THREE.LinearFilter;
      tex.minFilter = THREE.LinearFilter;
    } else {
      tex = new THREE.DataTexture(data, w, h, THREE.RGBAFormat, THREE.FloatType);
      tex.magFilter = THREE.NearestFilter;
      tex.minFilter = THREE.NearestFilter;
    }
    tex.mapping = THREE.EquirectangularReflectionMapping;
    tex.colorSpace = THREE.LinearSRGBColorSpace;
    tex.needsUpdate = true;
    return tex;
  }

  ScultaStudio.installHdrStudioEnv = function (stage, opts = {}) {
    const THREE = T();
    if (opts.pixelRatio && opts.pixelRatio > 1) {
      stage.renderer.setPixelRatio(opts.pixelRatio);
      stage.renderer.setSize(stage.W, stage.H, false);
    }
    stage.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    stage.renderer.toneMappingExposure = opts.exposure ?? 1.08;
    const pmrem = new THREE.PMREMGenerator(stage.renderer);
    pmrem.compileEquirectangularShader();
    const hdrTex = buildFloatHdrStudioTexture(stage.renderer, opts);
    const envRT = pmrem.fromEquirectangular(hdrTex);
    if (typeof stage.disposeHdrStudioEnv === 'function') {
      stage.disposeHdrStudioEnv();
    } else if (stage.scene.environment && stage.scene.environment !== envRT.texture && typeof stage.scene.environment.dispose === 'function') {
      stage.scene.environment.dispose();
    }
    stage.scene.environment = envRT.texture;
    stage.disposeHdrStudioEnv = () => {
      if (stage.scene.environment === envRT.texture) {
        stage.scene.environment = null;
      }
      envRT.dispose();
    };
    if ('environmentIntensity' in stage.scene) {
      stage.scene.environmentIntensity = opts.envIntensity ?? 1.25;
    }
    hdrTex.dispose();
    pmrem.dispose();
    return stage;
  };

  function makeBrushedMetalTexture(seed) {
    const THREE = T();
    const cv = document.createElement('canvas');
    cv.width = 512;
    cv.height = 512;
    const g = cv.getContext('2d');
    const rnd = seededNoise(seed || 104729);
    g.fillStyle = '#808080';
    g.fillRect(0, 0, 512, 512);
    for (let y = 0; y < 512; y++) {
      const base = 116 + Math.floor(rnd() * 26);
      g.fillStyle = `rgb(${base},${base},${base})`;
      g.fillRect(0, y, 512, 1);
      for (let k = 0; k < 4; k++) {
        const x0 = Math.floor(rnd() * 512);
        const len = 30 + Math.floor(rnd() * 140);
        const v = 96 + Math.floor(rnd() * 64);
        g.fillStyle = `rgba(${v},${v},${v},0.35)`;
        g.fillRect(x0, y, len, 1);
      }
    }
    const tex = new THREE.CanvasTexture(cv);
    tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
    tex.repeat.set(3, 3);
    tex.anisotropy = 8;
    return tex;
  }

  function makeBeadBlastTexture(seed) {
    const THREE = T();
    const cv = document.createElement('canvas');
    cv.width = 256;
    cv.height = 256;
    const g = cv.getContext('2d');
    const img = g.createImageData(256, 256);
    const rnd = seededNoise(seed || 33179);
    for (let i = 0; i < img.data.length; i += 4) {
      const v = 114 + Math.floor(rnd() * 28);
      img.data[i] = v;
      img.data[i + 1] = v;
      img.data[i + 2] = v;
      img.data[i + 3] = 255;
    }
    g.putImageData(img, 0, 0);
    const tex = new THREE.CanvasTexture(cv);
    tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
    tex.repeat.set(6, 6);
    tex.anisotropy = 8;
    return tex;
  }

  function makeContactShadowMesh(width, depth, opacity) {
    const THREE = T();
    const cv = document.createElement('canvas');
    cv.width = 512;
    cv.height = 512;
    const g = cv.getContext('2d');
    g.clearRect(0, 0, 512, 512);
    const rad = g.createRadialGradient(256, 256, 60, 256, 256, 245);
    rad.addColorStop(0.0, `rgba(12, 12, 14, ${opacity})`);
    rad.addColorStop(0.55, `rgba(12, 12, 14, ${opacity * 0.52})`);
    rad.addColorStop(0.82, `rgba(12, 12, 14, ${opacity * 0.14})`);
    rad.addColorStop(1.0, 'rgba(12, 12, 14, 0)');
    g.fillStyle = rad;
    g.fillRect(0, 0, 512, 512);
    const tex = new THREE.CanvasTexture(cv);
    const mat = new THREE.MeshBasicMaterial({
      map: tex,
      transparent: true,
      depthWrite: false,
      opacity: 1.0,
    });
    const plane = new THREE.Mesh(new THREE.PlaneGeometry(width, depth), mat);
    plane.rotation.x = -Math.PI / 2;
    plane.position.y = 0.003;
    return plane;
  }

  ScultaStudio.enhancePbrMaterials = function (root, opts = {}) {
    const THREE = T();
    const brushed = makeBrushedMetalTexture(opts.brushedSeed);
    const bead = makeBeadBlastTexture(opts.beadSeed);
    const envBoost = opts.envMapIntensity ?? 1.35;

    root.traverse((obj) => {
      if (!obj.isMesh || !obj.material) return;
      obj.castShadow = true;
      obj.receiveShadow = true;

      const mat = obj.material;
      const name = `${mat.name || ''} ${obj.name || ''}`.toLowerCase();
      const isGlass = /glass|oled|screen|lens|crystal/.test(name);
      const isAnodized = /anodized|chassis|slate|body|housing|bezel/.test(name);
      const isBrushed = /machined|brushed|aluminum|steel|brass|copper|chrome|titanium|jog|dial|gear|shaft|pinion|wheel/.test(name);
      const isMatte = /rubber|foot|feet|keycap|matte|grip/.test(name);

      const copyCommon = (dst) => {
        if (mat.map) dst.map = mat.map;
        if (mat.normalMap) {
          dst.normalMap = mat.normalMap;
          if (mat.normalScale) dst.normalScale.copy(mat.normalScale);
        }
        if (mat.emissive) dst.emissive.copy(mat.emissive);
        if (mat.emissiveIntensity !== undefined) dst.emissiveIntensity = mat.emissiveIntensity;
        if (mat.emissiveMap) dst.emissiveMap = mat.emissiveMap;
        if (mat.alphaMap) dst.alphaMap = mat.alphaMap;
        if (mat.transparent) dst.transparent = true;
        if (mat.opacity !== undefined) dst.opacity = mat.opacity;
        if (mat.side !== undefined) dst.side = mat.side;
        if (mat.vertexColors) dst.vertexColors = true;
        return dst;
      };

      if (isGlass) {
        obj.material = copyCommon(new THREE.MeshPhysicalMaterial({
          color: mat.color ? mat.color.clone() : new THREE.Color('#090c12'),
          metalness: 0.08,
          roughness: 0.05,
          clearcoat: 1.0,
          clearcoatRoughness: 0.04,
          reflectivity: 0.95,
          envMapIntensity: envBoost * 1.4,
        }));
        if (typeof mat.dispose === 'function') mat.dispose();
        return;
      }

      const phys = copyCommon(new THREE.MeshPhysicalMaterial({
        color: mat.color ? mat.color.clone() : new THREE.Color('#cccccc'),
        metalness: mat.metalness ?? 0.5,
        roughness: mat.roughness ?? 0.35,
        envMapIntensity: envBoost,
      }));

      if (isBrushed) {
        phys.bumpMap = brushed;
        phys.bumpScale = 0.0028;
        phys.roughnessMap = brushed;
        phys.roughness = Math.max(0.18, (mat.roughness ?? 0.24) * 1.05);
        phys.clearcoat = 0.18;
        phys.clearcoatRoughness = 0.22;
      } else if (isAnodized) {
        phys.bumpMap = bead;
        phys.bumpScale = 0.0022;
        phys.roughnessMap = bead;
        phys.roughness = Math.max(0.28, mat.roughness ?? 0.32);
        phys.clearcoat = 0.25;
        phys.clearcoatRoughness = 0.34;
      } else if (isMatte) {
        phys.bumpMap = bead;
        phys.bumpScale = 0.0032;
        phys.roughness = Math.max(0.45, mat.roughness ?? 0.65);
      }

      obj.material = phys;
      if (typeof mat.dispose === 'function') mat.dispose();
    });

    return {
      brushed,
      bead,
      dispose: () => {
        brushed.dispose();
        bead.dispose();
      },
    };
  };

  ScultaStudio.mountGlb = function (stage, url, opts = {}) {
    const THREE = T();
    const hero = new THREE.Group();
    stage.add(hero);
    const targetSize = opts.size || 4.2;
    const contactOpacity = opts.contactShadow ?? 0.42;

    const loaded = OM3.gltf(url).then((gltf) => {
      const model = gltf.scene;
      model.updateMatrixWorld(true);
      const rawBox = new THREE.Box3().setFromObject(model);
      const rawSize = rawBox.getSize(new THREE.Vector3());
      const maxDim = Math.max(rawSize.x, rawSize.y, rawSize.z, 1e-4);
      const scale = targetSize / maxDim;
      model.scale.setScalar(scale);
      model.updateMatrixWorld(true);

      const box = new THREE.Box3().setFromObject(model);
      const center = box.getCenter(new THREE.Vector3());
      const size = box.getSize(new THREE.Vector3());
      model.position.set(-center.x, -box.min.y, -center.z);
      model.updateMatrixWorld(true);

      let pbrMaps = null;
      if (opts.enhancePbr !== false) {
        pbrMaps = ScultaStudio.enhancePbrMaterials(model, opts.pbr || {});
      }

      hero.add(model);

      let contactShadow = null;
      if (contactOpacity > 0) {
        contactShadow = makeContactShadowMesh(size.x * 1.24, size.z * 1.28, contactOpacity);
        hero.add(contactShadow);
      }

      const attachedScreens = [];

      const wrapPivot = (nodeName) => {
        const node = model.getObjectByName(nodeName);
        if (!node || !node.parent) return null;
        model.updateMatrixWorld(true);
        const nBox = new THREE.Box3().setFromObject(node);
        const worldCenter = nBox.getCenter(new THREE.Vector3());
        const localCenter = node.parent.worldToLocal(worldCenter.clone());
        const pivot = new THREE.Group();
        pivot.name = `${nodeName}_pivot`;
        pivot.position.copy(localCenter);
        node.parent.add(pivot);
        node.position.sub(localCenter);
        pivot.add(node);
        return pivot;
      };

      // Attach a live CanvasTexture plane directly onto `node` in node-local space so
      // scaled models and wrapPivot()-animated lids keep the display rigidly attached.
      const attachScreenOnNode = (nodeName, canvasTexture, insetScale = 0.92, yOffset = 0.008) => {
        const node = model.getObjectByName(nodeName);
        if (!node) return null;
        hero.updateMatrixWorld(true);
        const invNodeWorld = node.matrixWorld.clone().invert();
        const localBox = new THREE.Box3();
        node.traverse((child) => {
          if (!child.isMesh || !child.geometry) return;
          if (!child.geometry.boundingBox) child.geometry.computeBoundingBox();
          const b = child.geometry.boundingBox.clone();
          const toNodeLocal = invNodeWorld.clone().multiply(child.matrixWorld);
          b.applyMatrix4(toNodeLocal);
          localBox.union(b);
        });
        if (localBox.isEmpty()) return null;
        const lSize = localBox.getSize(new THREE.Vector3());
        const lCenter = localBox.getCenter(new THREE.Vector3());
        const worldScale = new THREE.Vector3();
        node.getWorldScale(worldScale);
        const localYOffset = yOffset / Math.max(Math.abs(worldScale.y), 1e-4);
        const plane = new THREE.Mesh(
          new THREE.PlaneGeometry(lSize.x * insetScale, lSize.z * insetScale),
          new THREE.MeshBasicMaterial({
            map: canvasTexture,
            toneMapped: false,
            polygonOffset: true,
            polygonOffsetFactor: -2,
          })
        );
        plane.rotation.x = -Math.PI / 2;
        plane.position.set(lCenter.x, localBox.max.y + localYOffset, lCenter.z);
        node.add(plane);
        attachedScreens.push(plane);
        return plane;
      };

      const dispose = () => {
        if (pbrMaps && typeof pbrMaps.dispose === 'function') {
          pbrMaps.dispose();
        }
        if (contactShadow) {
          if (contactShadow.geometry) contactShadow.geometry.dispose();
          if (contactShadow.material) {
            if (contactShadow.material.map) contactShadow.material.map.dispose();
            contactShadow.material.dispose();
          }
        }
        for (const screen of attachedScreens) {
          if (screen.geometry) screen.geometry.dispose();
          if (screen.material) screen.material.dispose();
        }
      };

      return { hero, model, size, scale, contactShadow, wrapPivot, attachScreenOnNode, dispose };
    });

    return { hero, ready: loaded };
  };

  ScultaStudio.createOledCanvas = function (drawFn, width = 1024, height = 512) {
    const THREE = T();
    const cv = document.createElement('canvas');
    cv.width = width;
    cv.height = height;
    const ctx = cv.getContext('2d');
    const tex = new THREE.CanvasTexture(cv);
    tex.colorSpace = THREE.SRGBColorSpace;
    tex.anisotropy = 8;
    const update = (state) => {
      drawFn(ctx, width, height, state);
      tex.needsUpdate = true;
    };
    update({ t: 0, angleDeg: 0 });
    return { canvas: cv, texture: tex, update };
  };
})();
