<template>
  <div class="musicComposer nodrag nopan nowheel">
    <slot />
  </div>
</template>

<style scoped lang="scss">
.musicComposer {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  max-height: 62vh;
  overflow-x: hidden;
  overflow-y: auto;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  line-height: 1.5;

  :deep(:is(button, input, select, textarea)) {
    font: inherit;
  }

  :deep(button) {
    cursor: pointer;
    border: 0;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    &:disabled {
      cursor: not-allowed;
      opacity: 0.4;
    }
  }

  :deep(.fieldLabel),
  :deep(.rowLabel) {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-weight: 500;
    white-space: nowrap;
  }

  :deep(.segmentedControl) {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);

    button {
      padding: 5px 12px;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      background: transparent;
      white-space: nowrap;
      font-weight: 500;

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary);
      }

      &.selected,
      &[aria-pressed="true"] {
        color: var(--uiTextPrimary);
        background: var(--uiBgElevated);
        box-shadow: none;
      }
    }
  }

  :deep(.modelControlRow) {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: var(--uiSpace10) 14px;

    .modelField {
      flex: 1 1 200px;
      min-width: 180px;
    }

    .compactField {
      flex: 0 1 auto;
      max-width: 100%;
      width: auto;
    }

    .modeInline {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace6);
    }
  }

  :deep(.toggleChip) {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    height: 30px;
    padding: 0 12px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    user-select: none;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    input {
      width: 13px;
      height: 13px;
      margin: 0;
      accent-color: var(--uiAccent);
      cursor: inherit;
    }

    &:hover:not(.disabled) {
      color: var(--uiTextPrimary);
      background: var(--uiFillStrong);
    }

    &.checked {
      color: var(--uiTextPrimary);
      background: var(--uiFillStrong);
    }

    &.disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  :deep(.checkRow) {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
  }

  :deep(.workGrid) {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--uiSpace10) var(--uiSpace12);

    .fullSpan {
      grid-column: 1 / -1;
    }
  }

  :deep(.field) {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    width: 100%;
    min-width: 0;
    box-sizing: border-box;

    .fieldHeader {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace6);
    }

    > input,
    > select,
    > textarea {
      box-sizing: border-box;
      width: 100%;
      min-width: 0;
      padding: 7px 12px;
      border: 0;
      border-radius: var(--uiRadiusControl);
      color: var(--uiTextPrimary);
      background: var(--uiFillDefault);
      caret-color: var(--uiBrand);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &::placeholder {
        color: var(--uiTextTertiary);
      }

      &:hover:not(:disabled) {
        background: var(--uiFillStrong);
      }

      &:focus,
      &:focus-visible {
        outline: none;
        background: var(--uiBgElevated);
        box-shadow: none;
      }
    }

    > input,
    > select {
      height: 30px;
    }

    > textarea {
      border-radius: var(--uiRadiusMd);
      resize: vertical;
      line-height: 1.55;
    }

    .modelSelect,
    .el-select__wrapper,
    .el-select__selection {
      width: 100%;
      max-width: 100%;
      min-width: 0;
      box-sizing: border-box;
      overflow: hidden;
    }

    .el-select__wrapper {
      min-height: 30px;
      height: 30px;
    }
  }

  :deep(.lyricTags) {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace4);

    button {
      padding: 3px 10px;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      background: var(--uiFillDefault);
      font-size: var(--uiFontCaption);

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary);
        background: var(--uiFillStrong);
      }
    }
  }

  :deep(.advanced) {
    padding-top: var(--uiSpace4);

    summary {
      cursor: pointer;
      color: var(--uiTextSecondary);
      font-weight: 500;
      user-select: none;

      &:hover {
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFocusPlate);
      }
    }

    .advancedGrid {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(110px, 1fr));
      gap: var(--uiSpace10);
      margin-top: var(--uiSpace10);
    }
  }

  :deep(.composerSubmit) {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding-top: var(--uiSpace4);

    .priceHint {
      margin: 0;
      color: var(--uiTextSecondary);
      font-variant-numeric: tabular-nums;
    }

    .submitButton {
      flex-shrink: 0;
      height: 32px;
      padding: 0 18px;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextOnBrand);
      background: var(--uiBrandFill);
      box-shadow: none;
      font-weight: 500;

      &:hover:not(:disabled) {
        background: color-mix(in srgb, var(--uiBrandFill) 92%, var(--uiTextOnBrand));
      }

      &:active:not(:disabled),
      &:focus-visible:not(:disabled) {
        outline: none;
        color: var(--uiTextOnBrand);
        background: var(--uiBrandFillPressed);
      }
    }
  }

  @media (max-width: 560px) {
    :deep(.workGrid) {
      grid-template-columns: minmax(0, 1fr);
    }
  }
}
</style>
