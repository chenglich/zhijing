<script setup lang="ts">
const text = ref('orange'), choice = ref('one'), checked = ref(false), switched = ref(false), open = ref(false), busy = ref(false)
</script>
<template>
<UApp><main class="p-6 grid gap-4 bg-default text-default min-h-screen">
<h1>Theme contract probe</h1>
<UButton data-testid="button" @click="open=true">打开</UButton>
<UInput v-model="text" data-testid="input" aria-label="输入" />
<UTextarea v-model="text" data-testid="textarea" aria-label="多行" />
<USelect v-model="choice" :items="[{label:'One',value:'one'},{label:'Two',value:'two'}]" data-testid="select" aria-label="选择" />
<UCheckbox v-model="checked" data-testid="checkbox" label="集合成员" />
<USwitch v-model="switched" data-testid="switch" label="开关" />
<p data-testid="values">{{ text }} {{ choice }} {{ checked }} {{ switched }}</p>
<UModal v-model:open="open" title="对话框" description="关闭与焦点验证" :dismissible="!busy" :close="!busy"><template #body><UInput autofocus aria-label="弹层输入" /><UButton @click="busy=!busy" data-testid="busy">切换保存中</UButton><UButton @click="open=false">取消</UButton></template></UModal>
<IndexStrategy />
</main></UApp>
</template>
