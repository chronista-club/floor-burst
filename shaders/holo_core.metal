// Custom Metal Surface Shader Modifier for Holographic Core (`shaders/holo_core.metal`)
// Driven by CoreAudio playhead_time_us -> beatPhase
#pragma arguments
float beatPhase;
float pulseEnergy;

#pragma body
float fresnel = pow(1.0 - saturate(dot(_surface.view, _surface.normal)), 2.2);
float beatBurst = (1.0 - beatPhase) * pulseEnergy;
_surface.emission.rgb = _surface.diffuse.rgb * (0.35 + fresnel * 1.4 + beatBurst * 0.65);
