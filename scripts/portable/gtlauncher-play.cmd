@echo off
rem Starts the game through VIctory with the settings of scripts\play.ps1 -Fast -Stream.
rem Put gtlauncher.exe and the gtlauncher-*.cmd files in the game's folder (next to
rem game_scarlett_master.exe) and run this. A log is written to gtlauncher-logs\.
rem   gtlauncher-play.cmd raytracing    also turns the title's ray tracing on (slower)
rem   gtlauncher-play.cmd fsr3          AMD's PC upscaler, FSR 3.1, in place of the title's own
rem                                  (3840x2160 out; add balanced or performance for less in
rem                                  than quality's 2560x1440). Upscaling only (frame
rem                                  generation: framegen). Needs AMD's DLL: see
rem                                  gtlauncher-settings.cmd.
rem   gtlauncher-play.cmd fsr4          the same with FSR 4 where the card has it (else FSR 3.1)
rem   gtlauncher-play.cmd fsr3 framegen AMD's FSR frame generation on top (with fsr3 or fsr4):
rem                                  a frame made between each two of the game's. Needs
rem                                  amd_fidelityfx_framegeneration_dx12.dll next to the
rem                                  upscaler's DLL (AMD FSR SDK 2.4.0, Kits\FidelityFX\
rem                                  signedbin); without it, upscaling only (the log says
rem                                  so). The menu (F1, Game settings) turns it on and off.
rem                                  The game's HUD is kept out of interpolation.
rem   gtlauncher-play.cmd borderless    the whole screen without a frame, the picture at its own
rem                                  size in the middle (black sides on a wider screen)
rem   The prologue is skipped (the title's own -skipToIIS flag starts at the first part with
rem   Jason) and the world is drawn at low detail (textures at most 512 texels a side, a 1 GB
rem   texture level pool, every quality level at its lowest, draw distance 40 %) by default:
rem   add noprologue to play the prologue, and nodetail for the console's picture back.
rem   Streaming goes through the software page table by default, as scripts\play.ps1 does
rem   (VICTORY_SOFT_PAGES=1 with the title's maps, the wide clamp batches and joined sends played with it).
rem   gtlauncher-play.cmd nosoftpages   the streaming of the build of 2026-11-27 11:55 instead
rem                                  (docs/streaming-paths.md); "softpages" is still accepted.
rem The words go together in any order: gtlauncher-play.cmd fsr3 balanced borderless
setlocal
if not exist "%~dp0gtlauncher.exe" (
    echo gtlauncher.exe is not in this folder.
    pause
    exit /b 1
)
if not exist "%~dp0game_scarlett_master.exe" (
    echo game_scarlett_master.exe is not in this folder: put these files in the game's folder.
    pause
    exit /b 1
)
call "%~dp0gtlauncher-settings.cmd"
set "FSR_PROFILE=quality"
set "VICTORY_FSR_VERSION="
set "VICTORY_FSR_4K="
set "VICTORY_FSR_FRAMEGEN="
set "SOFT_PAGES=1"
set "LOW_DETAIL=1"
set "SKIP_PROLOGUE=1"
:words
if "%~1"=="" goto words_done
if /i "%~1"=="raytracing" set VICTORY_BVH_BUILDER=1
if /i "%~1"=="borderless" set VICTORY_BORDERLESS=1
if /i "%~1"=="nodetail" set "LOW_DETAIL="
if /i "%~1"=="noprologue" set "SKIP_PROLOGUE="
if /i "%~1"=="softpages" set "SOFT_PAGES=1"
if /i "%~1"=="nosoftpages" set "SOFT_PAGES="
if /i "%~1"=="fsr3" set "VICTORY_FSR_VERSION=3"
if /i "%~1"=="fsr4" set "VICTORY_FSR_VERSION=4"
if /i "%~1"=="framegen" set "VICTORY_FSR_FRAMEGEN=1"
if /i "%~1"=="quality" set "FSR_PROFILE=quality"
if /i "%~1"=="balanced" set "FSR_PROFILE=balanced"
if /i "%~1"=="performance" set "FSR_PROFILE=performance"
rem /1: %0 (this file's folder, %~dp0) stays.
shift /1
goto words
:words_done
if not defined SOFT_PAGES goto soft_done
set VICTORY_SOFT_PAGES=1
set VICTORY_SOFT_TITLE_MAPS=2
set VICTORY_SOFT_WRITE_PAGES=1
set VICTORY_INDIRECT_BATCH_WIDE=1
set VICTORY_CLAMP_SCAN=1
set VICTORY_JOIN_SEND=1
echo Streaming through the software page table (softpages)
:soft_done
if not defined LOW_DETAIL goto detail_done
set "VICTORY_TITLE_QUALITY=textureQuality=0,terrainQuality=0,terrainShadowQuality=0,treeQuality=0,imposterQuality=0,decalQuality=0,particleQuality=0,particleLightingQuality=0,reflectionQuality=0,mirrorQuality=0,hairQuality=0,ambientLightingQuality=0,lightingQuality=0,tessellation=0,volumetricsQuality=0,scatteringVolumeQuality=0,volumetricsLightingQuality=0,waterQuality=0,waterLightingQuality=0,waterReflectionQuality=0,waterRefractionQuality=0,waterSimulationQuality=0,waterTessellationQuality=0"
set VICTORY_TEXTURE_MAX=512
set VICTORY_TITLE_TEX_POOL_MB=1024
set VICTORY_NEAR_ONLY=0.4
echo Low detail: textures at most 512 texels a side, 1 GB level pool, draw distance 40 %%
:detail_done
if not defined VICTORY_FSR_VERSION goto fsr_done
set "VICTORY_FSR_4K=%FSR_PROFILE%"
if defined VICTORY_FIDELITYFX_DIR echo FSR %VICTORY_FSR_VERSION% %FSR_PROFILE%, AMD's DLL from %VICTORY_FIDELITYFX_DIR%
if not defined VICTORY_FIDELITYFX_DIR echo FSR %VICTORY_FSR_VERSION% %FSR_PROFILE%: AMD's DLL's folder from victory.toml [paths].fidelityfx_dir, see gtlauncher-settings.cmd
if defined VICTORY_FSR_FRAMEGEN echo Frame generation on (needs amd_fidelityfx_framegeneration_dx12.dll in the same folder)
:fsr_done
if defined VICTORY_FSR_FRAMEGEN if not defined VICTORY_FSR_4K (
    echo framegen needs fsr3 or fsr4: frame generation takes the PC upscaler's depth and motion vectors.
    pause
    exit /b 1
)

for /f %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "STAMP=%%i"
if not exist "%~dp0gtlauncher-logs" mkdir "%~dp0gtlauncher-logs"
set "VICTORY_LOG_FILE=%~dp0gtlauncher-logs\play-%STAMP%.log"
if defined SOFT_PAGES set "VICTORY_LOG_FILE=%~dp0gtlauncher-logs\play-%STAMP%-softpages.log"
echo Log: %VICTORY_LOG_FILE%

pushd "%~dp0"
if defined SKIP_PROLOGUE (
    "%~dp0gtlauncher.exe" run "%~dp0game_scarlett_master.exe" --execute -- -skipToIIS
) else (
    "%~dp0gtlauncher.exe" run "%~dp0game_scarlett_master.exe" --execute
)
set "CODE=%ERRORLEVEL%"
popd
echo gtlauncher.exe ended with code %CODE% (0 is normal).
>>"%VICTORY_LOG_FILE%" echo gtlauncher-play.cmd: gtlauncher.exe exited with %CODE%
pause
endlocal
