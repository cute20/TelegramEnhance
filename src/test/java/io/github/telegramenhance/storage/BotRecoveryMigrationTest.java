package io.github.telegramenhance.storage;

import static org.junit.jupiter.api.Assertions.*;
import io.github.telegramenhance.config.AppPaths;
import io.github.telegramenhance.library.ResourceModels.*;
import io.github.telegramenhance.transfer.*;
import io.github.telegramenhance.transfer.DownloadModels.*;
import java.nio.file.Path;
import java.sql.DriverManager;
import java.util.*;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class BotRecoveryMigrationTest {
    @TempDir Path directory;
    @Test void upgradesActualSchemaNineteenWithoutInventingLegacyRecipesOrChangingTaskSnapshots()throws Exception{
        var paths=new AppPaths(directory.resolve("data"));String taskId;
        try(var database=new Database(paths)){
            var repository=new DownloadRepository(database);var ref=new MessageRef("71","101",null);var media=new Media("1:71:101:0",ref,"BOT","DOCUMENT","keep.bin",37,"");
            var post=new Post("bot:72:71:100","1","71","bot","100","title","",null,List.of(ref),List.of(media),null,null,List.of(),false,"PARTIAL",List.of());
            var task=repository.create("1",UUID.randomUUID().toString(),"f",post,directory.resolve("out"),List.of(new FrozenFile(media,"stable",37,"keep.bin",new BotFileReference(7,"old-reference"))));taskId=task.id();repository.pause("1",taskId);
            database.write(c->{try(var s=c.createStatement()){s.execute("DROP TABLE bot_download_sources");s.execute("DROP TABLE bot_download_recovery");s.execute("PRAGMA user_version=19");}return null;});
        }
        try(var database=new Database(paths)){
            assertEquals(Database.SCHEMA_VERSION,database.diagnostics().get("schemaVersion"));var task=new DownloadRepository(database).task("1",taskId);
            assertEquals("PAUSED",task.state());assertEquals("stable",task.items().getFirst().file().uniqueId());assertEquals("old-reference",task.items().getFirst().file().botReference().remoteId());
            database.read(c->{try(var s=c.createStatement();var r=s.executeQuery("SELECT (SELECT count(*) FROM bot_download_recovery)+(SELECT count(*) FROM bot_download_sources)")){assertTrue(r.next());assertEquals(0,r.getInt(1));}return null;});
            try(var backup=DriverManager.getConnection("jdbc:sqlite:"+database.diagnostics().get("lastMigrationBackup"));var s=backup.createStatement();var r=s.executeQuery("PRAGMA user_version")){assertTrue(r.next());assertEquals(19,r.getInt(1));}
        }
    }
}
