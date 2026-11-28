package io.github.telegramenhance.api;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;
import static org.springframework.test.web.servlet.request.MockMvcRequestBuilders.*;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.*;
import io.github.telegramenhance.storage.SettingsService.*;
import io.github.telegramenhance.telegram.TelegramService;
import java.util.concurrent.*;
import org.junit.jupiter.api.Test;
import org.springframework.test.web.servlet.setup.MockMvcBuilders;

class ProxySettingsControllerTest {
    private static final String INPUT="{\"apiId\":1001,\"apiHash\":\"\",\"proxy\":{\"type\":\"DIRECT\",\"host\":\"\",\"port\":0,\"username\":\"\",\"password\":\"\"}}";
    @Test void proxySavingIsAsyncAndUsesAnExplicitTimeoutForCandidateTestingAndRollback()throws Exception{
        var telegram=mock(TelegramService.class);var pending=new CompletableFuture<SettingsView>();
        when(telegram.saveSettings(any(),any())).thenReturn(pending);
        var mvc=MockMvcBuilders.standaloneSetup(new WorkbenchController(null,telegram,null,null,null)).setControllerAdvice(new ApiErrors()).build();
        var request=mvc.perform(put("/api/settings").contentType("application/json").content(INPUT)).andExpect(request().asyncStarted()).andReturn();
        assertEquals(60_000,request.getRequest().getAsyncContext().getTimeout());
        pending.complete(new SettingsView(1001,true,new ProxyView("DIRECT","",0,"",true)));
        mvc.perform(asyncDispatch(request)).andExpect(status().isOk()).andExpect(jsonPath("$.proxy.type").value("DIRECT"))
                .andExpect(jsonPath("$.apiHash").doesNotExist()).andExpect(jsonPath("$.proxy.password").doesNotExist());
        verify(telegram,never()).disconnect(anyBoolean());verify(telegram,never()).connect();
    }
    @Test void aWrappedUnconfirmedRollbackReturnsItsSafeExplanationRatherThanClaimingRestoration()throws Exception{
        var telegram=mock(TelegramService.class);
        when(telegram.saveSettings(any(),any())).thenReturn(CompletableFuture.failedFuture(new CompletionException(new TelegramService.ProxySwitchUnconfirmed())));
        var mvc=MockMvcBuilders.standaloneSetup(new WorkbenchController(null,telegram,null,null,null)).setControllerAdvice(new ApiErrors()).build();
        var request=mvc.perform(put("/api/settings").contentType("application/json").content(INPUT)).andExpect(request().asyncStarted()).andReturn();
        mvc.perform(asyncDispatch(request)).andExpect(status().isServiceUnavailable())
                .andExpect(jsonPath("$.message").value(org.hamcrest.Matchers.containsString("回退未确认")));
    }
    @Test void aRejectedCandidateRetainsItsSafeReasonThroughTheAsyncRoute()throws Exception{
        var telegram=mock(TelegramService.class);
        when(telegram.saveSettings(any(),any())).thenReturn(CompletableFuture.failedFuture(new IllegalArgumentException("新代理连接检查未通过，保存设置未变")));
        var mvc=MockMvcBuilders.standaloneSetup(new WorkbenchController(null,telegram,null,null,null)).setControllerAdvice(new ApiErrors()).build();
        var request=mvc.perform(put("/api/settings").contentType("application/json").content(INPUT)).andExpect(request().asyncStarted()).andReturn();
        mvc.perform(asyncDispatch(request)).andExpect(status().isBadRequest()).andExpect(jsonPath("$.message").value("新代理连接检查未通过，保存设置未变"));
    }
    @Test void requestTimeoutExpiresTheSaveGateAndReturnsAnHonestUnknownResult()throws Exception{
        var telegram=mock(TelegramService.class);var pending=new CompletableFuture<SettingsView>();
        var gate=new java.util.concurrent.atomic.AtomicReference<java.util.function.BooleanSupplier>();
        when(telegram.saveSettings(any(),any())).thenAnswer(call->{gate.set(call.getArgument(1));return pending;});
        var mvc=MockMvcBuilders.standaloneSetup(new WorkbenchController(null,telegram,null,null,null)).setControllerAdvice(new ApiErrors()).build();
        var request=mvc.perform(put("/api/settings").contentType("application/json").content(INPUT)).andExpect(request().asyncStarted()).andReturn();
        assertTrue(gate.get().getAsBoolean());
        var context=(org.springframework.mock.web.MockAsyncContext)request.getRequest().getAsyncContext();
        for(var listener:context.getListeners())listener.onTimeout(new jakarta.servlet.AsyncEvent(context));
        assertFalse(gate.get().getAsBoolean());
        mvc.perform(asyncDispatch(request)).andExpect(status().isServiceUnavailable())
                .andExpect(jsonPath("$.message").value(org.hamcrest.Matchers.containsString("核对结果")));
    }
}
