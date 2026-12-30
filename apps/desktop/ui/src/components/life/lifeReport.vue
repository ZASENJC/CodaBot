<template>
  <section class="lifeReport">
    <div class="day">
      <strong>个人日报</strong>
      <span>{{ report.overview.count }} 条记录 · {{ report.overview.pending }} 项待办</span>
      <span>收入 {{ money(report.overview.income) }}</span>
      <span>净支出 {{ money(report.overview.expense) }}</span>
    </div>
    <div class="month">
      <strong>{{ report.months.at(-1)?.label }}</strong>
      <span>收入 {{ money(report.monthlyIncome) }}</span>
      <span>净支出 {{ money(report.monthlyExpense) }}</span>
      <span v-if="report.budget">预算剩余 {{ money(report.budget - report.monthlyExpense) }}</span>
      <span>计划续费 {{ money(report.recurring) }}</span>
    </div>
    <div class="charts">
      <section v-for="chart in charts" :key="chart.name" class="chart">
        <strong>{{ chart.name }}</strong>
        <div class="bar" v-for="item in chart.rows" :key="item.label">
          <span>{{ item.label }}</span>
          <span class="track" aria-hidden="true">
            <span :class="{ credit: item.cents < 0 }" :style="{ width: Math.abs(item.cents) / chart.max * 100 + '%' }" />
          </span>
          <span>{{ money(item.cents) }}</span>
        </div>
      </section>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { LifeReport, LifeBucket } from "@coda/contracts/clientPolicy";
import { money } from "./records";

const props = defineProps<{ report: LifeReport }>();
function chart(name: string, rows: LifeBucket[]) {
  return { name, rows, max: rows.reduce((max, b) => Math.max(max, Math.abs(b.cents)), 1) };
}
const charts = computed(() => [
  chart("近六个月净支出", props.report.months),
  chart("本月分类净支出", props.report.categories),
].filter(c => c.rows.length));
</script>

<style lang="scss" scoped>
.lifeReport {
  display: grid;
  gap: var(--uiSpace12);
  font-variant-numeric: tabular-nums;
  strong { color: var(--uiTextPrimary); }
  .day, .month {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace12);
    align-items: center;
    color: var(--uiTextSecondary);
  }
  .charts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 280px), 1fr));
    gap: var(--uiSpace16);

    .chart {
      max-height: 220px;
      overflow: auto;
      .bar {
        display: grid;
        grid-template-columns: 26% 1fr minmax(28%, auto);
        align-items: center;
        gap: var(--uiSpace8);
        margin-top: var(--uiSpace8);
        overflow-wrap: anywhere;
        span:last-child { text-align: end; }
        .track {
          display: block;
          height: 7px;
          border-radius: 4px;
          background: var(--uiFillDefault);
          span {
            display: block;
            height: 100%;
            border-radius: inherit;
            background: var(--uiBrand);
            &.credit { background: var(--uiTextSecondary); }
          }
        }
      }
    }
  }
}
</style>
